//! Decode one paused video frame in a disposable, headless GStreamer process.
use crate::{Error, Result};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::Path,
    process::{Child, Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

const HELPER: &str = include_str!("poster.js");
const TIMEOUT: Duration = Duration::from_secs(12);

/// Write a JPEG to a fresh, private staging path (possibly already created).
/// The source is opened read-only, following symlinks, and never reopened by name.
pub fn write(source: &Path, destination: &Path) -> Result<()> {
    let extract = || -> Result<()> {
        let deadline = Instant::now() + TIMEOUT;
        let input = open_video(source)?;
        let output = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
            .open(destination)
            .map_err(|e| Error::from(e).context("Could not open the poster staging file"))?;
        let metadata = output.metadata()?;
        if !metadata.is_file() || metadata.len() != 0 {
            return Err(Error::new("Expected a fresh, empty poster staging file"));
        }
        let result = decode(input, &output, deadline);
        if result.is_err() {
            // The helper has been reaped. Leave even a pre-created file retryable.
            output.set_len(0)?;
        }
        result
    };
    extract().map_err(|e| {
        e.context(format!(
            "Could not create a poster for {}",
            source.display()
        ))
    })
}

/// Cheap chooser check. Full decoding happens only on Apply.
pub fn check_source(path: &Path) -> Result<()> {
    open_video(path).map(drop)
}

fn open_video(path: &Path) -> Result<File> {
    if !path.is_absolute() || path.to_str().is_none_or(|name| name.contains('\0')) {
        return Err(Error::new(
            "Choose a local video file with an absolute UTF-8 path.",
        ));
    }
    let read_error = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => Error::new("The file is missing."),
        io::ErrorKind::PermissionDenied => Error::new("Permission to read the file was denied."),
        _ => Error::new(format!("Could not read the file ({error}).")),
    };
    if !fs::metadata(path).map_err(read_error)?.is_file() {
        return Err(Error::new("Choose a regular local video file"));
    }
    // O_NONBLOCK prevents a swapped symlink/FIFO from hanging the caller.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(read_error)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(Error::new("Choose a regular local video file"));
    }
    if metadata.len() == 0 {
        return Err(Error::new("The video file is empty"));
    }

    // playbin can preroll a standalone image as a one-frame video. Sniff
    // bytes, not the filename, just like the live playback helper.
    let mut header = [0; 4096];
    let n = metadata.len().min(header.len() as u64) as usize;
    file.read_exact_at(&mut header[..n], 0)?;
    let (kind, _) = gio::content_type_guess(None::<&Path>, &header[..n]);
    if kind.starts_with("image/") {
        return Err(Error::new("Choose a video file, not a still image"));
    }
    Ok(file)
}

fn decode(input: File, output: &File, deadline: Instant) -> Result<()> {
    // A verbose plugin cannot fill a stderr pipe and deadlock the wait loop.
    let diagnostics = tempfile::tempfile()?;
    let mut child = Command::new("gjs")
        .args(["-c", HELPER])
        .stdin(input)
        .stdout(output.try_clone()?)
        .stderr(diagnostics.try_clone()?)
        .spawn()
        .map_err(|e| Error::from(e).context("Could not start the GJS video decoder"))?;
    let status = wait_until(&mut child, deadline)?;
    if !status.success() {
        let end = diagnostics.metadata()?.len();
        let size = end.min(2048);
        let mut bytes = vec![0; size as usize];
        diagnostics.read_exact_at(&mut bytes, end - size)?;
        let detail = String::from_utf8_lossy(&bytes);
        return Err(Error::new(if detail.trim().is_empty() {
            format!("The video decoder exited with {status}")
        } else {
            detail.trim().to_owned()
        }));
    }

    let size = output.metadata()?.len();
    let mut start = [0; 2];
    let mut end = [0; 2];
    if size >= 4 {
        output.read_exact_at(&mut start, 0)?;
        output.read_exact_at(&mut end, size - 2)?;
    }
    if start != [0xff, 0xd8] || end != [0xff, 0xd9] {
        return Err(Error::new(
            "The video decoder did not write a complete JPEG",
        ));
    }
    Ok(())
}

// Bound initialization, preroll, conversion and teardown, including a decoder
// stuck in native code (which an in-process GJS/GLib timer could not interrupt).
fn wait_until(child: &mut Child, deadline: Instant) -> Result<ExitStatus> {
    let problem = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(e) => break Error::from(e).context("Could not wait for the video decoder"),
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break Error::new("Timed out creating the video poster");
        }
        thread::sleep(remaining.min(Duration::from_millis(25)));
    };
    let _ = child.kill(); // It may already have exited since try_wait().
    child.wait()?;
    Err(problem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn rejects_missing_nonregular_empty_and_disguised_images() {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("not actually video.mp4");
        let poster = root.path().join("poster.jpg");
        assert!(write(&input, &poster).is_err());
        assert!(write(root.path(), &poster).is_err());
        let pipe = root.path().join("pipe.mp4");
        assert!(
            Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            write(&pipe, &poster)
                .unwrap_err()
                .to_string()
                .contains("regular")
        );
        File::create(&input).unwrap();
        assert!(
            write(&input, &poster)
                .unwrap_err()
                .to_string()
                .contains("empty")
        );
        fs::write(&input, b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(
            write(&input, &poster)
                .unwrap_err()
                .to_string()
                .contains("still image")
        );
        assert!(!poster.exists());
    }

    #[test]
    fn does_not_overwrite_existing_files_or_follow_staging_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("video");
        let poster = root.path().join("poster.jpg");
        fs::write(&input, b"preserve me").unwrap();
        assert!(write(&input, &input).is_err());
        symlink(&input, &poster).unwrap();
        assert!(write(&input, &poster).is_err());
        assert_eq!(fs::read(input).unwrap(), b"preserve me");
    }

    #[test]
    fn ends_a_stalled_decoder() {
        use std::os::unix::process::ExitStatusExt;
        let mut stalled = Command::new("sleep").arg("60").spawn().unwrap();
        let err = wait_until(&mut stalled, Instant::now() + Duration::from_millis(50)).unwrap_err();
        assert!(err.to_string().contains("Timed out"));
        assert_eq!(
            stalled.try_wait().unwrap().unwrap().signal(),
            Some(libc::SIGKILL)
        );
    }

    #[test]
    #[ignore = "requires GJS, GStreamer GI and gst-launch-1.0 with base/good plugins"]
    fn extracts_a_real_frame_and_rejects_nonvideo() {
        use gdk_pixbuf::Pixbuf;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        fn fixture(path: &Path, pipeline: &str) {
            assert!(
                Command::new("gst-launch-1.0")
                    .arg("-q")
                    .args(pipeline.split_ascii_whitespace())
                    .args(["!", "fdsink", "fd=1"])
                    .stdout(File::create(path).unwrap())
                    .status()
                    .unwrap()
                    .success()
            );
        }

        let root = tempfile::tempdir().unwrap();
        let input = root.path().join("test video.mov");
        let link = root.path().join("- $(not a command) ' # &.mp4");
        let poster = root.path().join("poster.jpg");
        fixture(
            &input,
            concat!(
                "videotestsrc num-buffers=3 pattern=red ! ",
                "video/x-raw,width=4096,height=256,pixel-aspect-ratio=2/1 ! ",
                "jpegenc ! taginject tags=image-orientation=rotate-90 ! qtmux",
            ),
        );
        symlink(&input, &link).unwrap();
        let staging = File::create_new(&poster).unwrap();
        staging
            .set_permissions(fs::Permissions::from_mode(0o600))
            .unwrap();
        write(&link, &poster).unwrap();
        assert_eq!(
            staging.metadata().unwrap().ino(),
            fs::metadata(&poster).unwrap().ino()
        );
        let decoded = Pixbuf::from_file(&poster).unwrap();
        // 4096×256 anamorphic → 8192×256 display → portrait → capped at 3840.
        assert_eq!((decoded.width(), decoded.height()), (120, 3840));
        let pixels = decoded.read_pixel_bytes();
        assert!(pixels[0] > 200 && pixels[1] < 30 && pixels[2] < 30);

        let other = root.path().join("other.jpg");
        assert!(
            write(&poster, &other)
                .unwrap_err()
                .to_string()
                .contains("still image")
        );
        fixture(&input, "audiotestsrc num-buffers=3 ! wavenc");
        assert!(
            write(&link, &other)
                .unwrap_err()
                .to_string()
                .contains("video stream")
        );
        fs::write(&input, b"broken video").unwrap();
        assert!(write(&link, &other).is_err());
        assert_eq!(fs::metadata(&other).unwrap().len(), 0);
        assert_eq!(fs::metadata(&other).unwrap().mode() & 0o777, 0o600);

        if let Some(video) = std::env::var_os("DAYLIGHT_TEST_VIDEO") {
            write(Path::new(&video), &other).unwrap();
            let frame = Pixbuf::from_file(&other).unwrap();
            eprintln!(
                "Decoded supplied video: {}×{}, {} JPEG bytes",
                frame.width(),
                frame.height(),
                fs::metadata(&other).unwrap().len()
            );
        }
    }
}
