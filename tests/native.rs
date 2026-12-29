#![cfg(feature = "desktop")]

use daylight::{
    application::{
        collections,
        ports::{Desktop, Key},
        wallpaper,
    },
    domain::{Collection, CollectionKind, DAY_SECONDS, Format, ImageSchedule, Media},
    gnome::{clock::LocalClock, settings::GnomeDesktop},
    images::{import_image, rebuild_thumbnail},
    storage::Store,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    thread,
    time::{Duration, Instant},
};

fn fixture(ext: &str) -> Vec<u8> {
    let b64 = include_str!("fixtures/codecs.txt")
        .lines()
        .find_map(|line| {
            let (key, b64) = line.split_once(' ')?;
            (key == ext).then_some(b64)
        })
        .unwrap();
    glib::base64_decode(b64)
}

fn store(at: &Path) -> Store {
    Store::new(
        at.join("managed data & #"),
        at.join("state"),
        at.join("cache"),
    )
}

#[test]
fn imports_all_four_formats_by_content_and_rebuilds_thumbnails_without_the_sources() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    for (ext, format) in [
        ("png", Format::Png),
        ("jpg", Format::Jpeg),
        ("webp", Format::Webp),
        ("avif", Format::Avif),
    ] {
        let path = dir.path().join("mislabeled-as-not-a-picture.txt");
        let original = fixture(ext);
        fs::write(&path, &original).unwrap();
        let asset = match import_image(&store, &path, &AtomicBool::new(false)) {
            Ok(asset) => asset,
            Err(error)
                if format == Format::Avif
                    && std::env::var_os("DAYLIGHT_REQUIRE_AVIF").is_none()
                    && !gdk_pixbuf::Pixbuf::formats()
                        .iter()
                        .any(|f| f.mime_types().iter().any(|mime| mime == "image/avif")) =>
            {
                eprintln!("No AVIF loader advertised on this test host: {error}");
                continue;
            }
            Err(error) => panic!("Failed to import {ext}: {error}"),
        };
        assert_eq!((asset.format, asset.width, asset.height), (format, 64, 32));
        fs::remove_file(path).unwrap();
        assert_eq!(fs::read(store.asset_path(&asset)).unwrap(), original);
        let thumbnail = store.thumbnail_path(&asset.id);
        fs::remove_file(&thumbnail).unwrap();
        rebuild_thumbnail(&store, &asset).unwrap();
        let pixbuf = gdk_pixbuf::Pixbuf::from_file(thumbnail).unwrap();
        assert_eq!((pixbuf.width(), pixbuf.height()), (64, 32));
    }

    let bogus = dir.path().join("fake.avif");
    fs::write(&bogus, b"not an image").unwrap();
    assert!(import_image(&store, &bogus, &AtomicBool::new(false)).is_err());
    fs::write(&bogus, &fixture("png")[..20]).unwrap();
    assert!(import_image(&store, &bogus, &AtomicBool::new(false)).is_err());
    fs::write(&bogus, fixture("png")).unwrap();
    assert!(import_image(&store, &bogus, &AtomicBool::new(true)).is_err());
}

fn populated(store: &Store, path: &Path) -> Collection {
    let mut collection = collections::create(store).unwrap();
    for (slot, (name, ext)) in images(&mut collection).slots.iter_mut().zip([
        ("dawn", "png"),
        ("day", "jpg"),
        ("dusk", "webp"),
        ("night", "png"),
    ]) {
        let source = path.join(format!("{name}.{ext}"));
        fs::write(&source, fixture(ext)).unwrap();
        slot.asset = Some(
            import_image(store, &source, &AtomicBool::new(false))
                .unwrap()
                .id,
        );
        fs::remove_file(source).unwrap();
    }
    collections::save(store, collection).unwrap()
}

fn images(scene: &mut Collection) -> &mut ImageSchedule {
    let Media::Images(images) = &mut scene.media else {
        panic!("expected image collection")
    };
    images
}

fn verify_parser(xml: &Path, fade: u32) {
    if std::env::var_os("DAYLIGHT_GNOME_PARSER").is_some() {
        let result = Command::new("/usr/bin/python3")
            .args(["-c", include_str!("native/verify-slideshow.py")])
            .arg(xml)
            .arg(fade.to_string())
            .status()
            .unwrap();
        assert!(
            result.success(),
            "installed GnomeBG rejected Daylight's slideshow"
        );
    }
}

#[test]
fn actual_gio_adapter_applies_two_uris_and_resets_the_original_backend_values() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(dir.path());
    let mut scene = populated(&store, dir.path());
    let desktop = GnomeDesktop::with_backend(gio::memory_settings_backend_new()).unwrap();
    // The test below verifies both the explicit-value and reset paths.
    let before = desktop.read().unwrap();
    let old = dir.path().join("previous.png");
    fs::write(&old, fixture("png")).unwrap();
    let old_uri = gio::prelude::FileExt::uri(&gio::File::for_path(&old)).to_string();
    // Both keys need a readable file: restore checks the schema default when a key is unset,
    // and CI images do not ship those wallpaper files.
    desktop
        .commit(&Key::URIS.map(|key| (key, Some(old_uri.clone()))).into())
        .unwrap();
    let previous = desktop.read().unwrap();
    for fade in [60, 0] {
        images(&mut scene).fade_seconds = fade;
        scene = collections::save(&store, scene).unwrap();
        wallpaper::apply(
            &store,
            &desktop,
            &LocalClock,
            &scene.id,
            scene.revision,
            true,
        )
        .unwrap();
        let applied = desktop.read().unwrap();
        assert!(applied[&Key::PictureUri].effective.contains("%20"));
        assert_eq!(applied[&Key::PictureUri], applied[&Key::PictureUriDark]);
        let file = desktop
            .local_path(&applied[&Key::PictureUri].effective)
            .unwrap();
        verify_parser(&file, fade);
    }
    wallpaper::restore(&store, &desktop, false).unwrap();
    assert_eq!(desktop.read().unwrap(), previous);
    desktop
        .commit(&Key::URIS.map(|key| (key, None)).into())
        .unwrap();
    assert_eq!(desktop.read().unwrap(), before);
}

fn session_root() -> PathBuf {
    let root = PathBuf::from(
        std::env::var_os("DAYLIGHT_PRIVATE_DCONF_ROOT").expect("use tests/native/session.py"),
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("daylight-session-")
    );
    assert_eq!(
        PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap()),
        root.join("config")
    );
    assert_eq!(
        PathBuf::from(std::env::var_os("DCONF_PROFILE").unwrap()),
        root.join("dconf-profile")
    );
    root
}

#[test]
#[ignore = "requires tests/native/session.py to create a disposable GNOME and dconf session"]
fn dconf_private_session() {
    let root = session_root();
    let store = store(&root);
    let mut collection = populated(&store, &root);
    let desktop = GnomeDesktop::connect().unwrap();
    let before = desktop.read().unwrap();
    wallpaper::apply(
        &store,
        &desktop,
        &LocalClock,
        &collection.id,
        collection.revision,
        true,
    )
    .unwrap();
    let current = desktop.read().unwrap();
    for key in Key::URIS {
        let result = Command::new("gsettings")
            .args(["get", "org.gnome.desktop.background", key.name()])
            .output()
            .unwrap();
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8_lossy(&result.stdout).trim(),
            format!("'{}'", current[&key].effective)
        );
    }
    verify_parser(
        &desktop
            .local_path(&current[&Key::PictureUri].effective)
            .unwrap(),
        images(&mut collection).fade_seconds,
    );
    wallpaper::restore(&store, &desktop, false).unwrap();
    assert_eq!(desktop.read().unwrap(), before);
}

// R and G encode source coordinates; B blinks even at a stationary sample.
fn write_live_fixture(path: &Path, width: usize, height: usize, par: &str) {
    use std::{io::Write, process::Stdio};
    let pipeline = format!(
        "fdsrc ! rawvideoparse format=rgb width={width} height={height} \
         pixel-aspect-ratio={par} framerate=8/1 ! videoconvert ! video/x-raw,format=I420 \
         ! vp8enc deadline=1 target-bitrate=4000000 ! webmmux ! fdsink fd=1"
    );
    let mut encoder = Command::new("gst-launch-1.0")
        .arg("-q")
        .args(pipeline.split_ascii_whitespace())
        .stdin(Stdio::piped())
        .stdout(fs::File::create(path).unwrap())
        .spawn()
        .unwrap();
    let mut input = encoder.stdin.take().unwrap();
    let phases = [32, 224].map(|blue| {
        (0..height)
            .flat_map(|y| {
                (0..width).flat_map(move |x| {
                    [
                        (255 * x / (width - 1)) as u8,
                        (255 * y / (height - 1)) as u8,
                        blue,
                    ]
                })
            })
            .collect::<Vec<_>>()
    });
    for phase in phases.iter().cycle().take(12) {
        input.write_all(phase).unwrap();
    }
    drop(input);
    assert!(encoder.wait().unwrap().success());
}

fn run_live_session(mode: &str, test: &str) {
    assert!(
        Command::new("/usr/bin/python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/native/session.py"
            ))
            .args([mode, "--"])
            .arg(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", test, "--nocapture"])
            .status()
            .unwrap()
            .success()
    );
}

fn apply_video(store: &Store, desktop: &GnomeDesktop, source: &Path) -> Collection {
    let mut scene = collections::create_with_kind(store, CollectionKind::Video).unwrap();
    let Media::Video(video) = &mut scene.media else {
        unreachable!()
    };
    video.live_video = Some(source.into());
    let scene = collections::save(store, scene).unwrap();
    wallpaper::apply(store, desktop, &LocalClock, &scene.id, scene.revision, true).unwrap();
    scene
}

#[test]
#[ignore = "starts a private GNOME Shell with offset 16:10 and 16:9 monitors; run make test-live"]
fn live_framebuffer_edges_private_session() {
    if std::env::var("DAYLIGHT_OBSERVE_LIVE_EDGES").as_deref() != Ok("1") {
        run_live_session("--live-edges", "live_framebuffer_edges_private_session");
        return;
    }

    let root = session_root();
    let source = root.join("coordinate-blink.webm");
    write_live_fixture(&source, 1920, 1080, "1/1");
    let store = Store::from_xdg().unwrap();
    let desktop = GnomeDesktop::connect().unwrap();
    apply_video(&store, &desktop, &source);
    assert!(
        Command::new("/usr/bin/python3")
            .args(["-c", include_str!("native/check-edge-updates.py")])
            .status()
            .unwrap()
            .success()
    );
}

#[test]
#[ignore = "starts a private GNOME Shell 50 Wayland session; run make test-live"]
fn live_wallpaper_private_session() {
    use daylight::gnome::live::{ExtensionStatus, enable_extension, extension_status};

    if std::env::var("DAYLIGHT_OBSERVE_LIVE").as_deref() != Ok("1") {
        run_live_session("--live", "live_wallpaper_private_session");
        return;
    }

    let root = session_root();
    let (source, loop_seconds) = if let Some(video) = std::env::var_os("DAYLIGHT_TEST_VIDEO") {
        let video =
            fs::canonicalize(video).expect("DAYLIGHT_TEST_VIDEO must be a readable local file");
        let path = root.join("video with spaces & #.mp4");
        std::os::unix::fs::symlink(video, &path).unwrap();
        (
            path,
            std::env::var("DAYLIGHT_TEST_LOOP_SECONDS").unwrap_or_else(|_| "0".into()),
        )
    } else {
        let path = root.join("video with spaces & #.webm");
        // 128×256 coded with 2:1 pixels displays as a square; neither
        // monitor's crop can be obtained from the other monitor's crop.
        write_live_fixture(&path, 128, 256, "2/1");
        (path, "1.5".into())
    };
    assert!(source.is_file(), "Missing fixture: {}", source.display());
    let check = |mode: &str| {
        assert!(
            Command::new("/usr/bin/python3")
                .args(["-c", include_str!("native/check-live.py"), mode])
                .arg(&source)
                .arg(&loop_seconds)
                .status()
                .unwrap()
                .success()
        );
    };

    let store = Store::from_xdg().unwrap();
    let desktop = GnomeDesktop::connect().unwrap();
    let previous = root.join("previous.png");
    fs::write(&previous, fixture("png")).unwrap();
    let uri = gio::prelude::FileExt::uri(&gio::File::for_path(&previous)).to_string();
    desktop
        .commit(
            &[
                (Key::PictureUri, Some(uri.clone())),
                (Key::PictureUriDark, Some(uri)),
                (Key::PictureOptions, Some("zoom".into())),
            ]
            .into(),
        )
        .unwrap();
    let before = desktop.read().unwrap();
    check("original");
    let scene = apply_video(&store, &desktop, &source);
    assert!(store.library().unwrap().assets.is_empty());
    let uri = &desktop.read().unwrap()[&Key::PictureUri].effective;
    let poster = desktop.local_path(uri).unwrap();
    assert!(poster.ends_with("poster.jpg") && !poster.with_file_name("wallpaper.xml").exists());
    let decoded = gdk_pixbuf::Pixbuf::from_file(poster).unwrap();
    assert!(decoded.width() > 0 && decoded.height() > 0);
    if std::env::var_os("DAYLIGHT_TEST_VIDEO").is_none() {
        assert_eq!((decoded.width(), decoded.height()), (256, 256));
    }
    check("baseline");
    assert_eq!(extension_status().unwrap(), ExtensionStatus::Disabled);
    enable_extension().unwrap();
    check("playing");
    assert_eq!(extension_status().unwrap(), ExtensionStatus::Enabled);

    // Apply a real image collection while both monitors are playing. A single
    // known image in all four slots makes this pixel check time-independent.
    let mut still = collections::create(&store).unwrap();
    let image = import_image(&store, &previous, &AtomicBool::new(false)).unwrap();
    for slot in &mut images(&mut still).slots {
        slot.asset = Some(image.id.clone());
    }
    let still = collections::save(&store, still).unwrap();
    wallpaper::apply(
        &store,
        &desktop,
        &LocalClock,
        &still.id,
        still.revision,
        true,
    )
    .unwrap();
    check("images");
    wallpaper::apply(
        &store,
        &desktop,
        &LocalClock,
        &scene.id,
        scene.revision,
        true,
    )
    .unwrap();
    let mut edited = scene;
    let Media::Video(video) = &mut edited.media else {
        unreachable!()
    };
    video.play_in_power_saver = false;
    let saved = collections::save(&store, edited).unwrap();
    check("motion"); // A saved preference is not an applied preference.
    wallpaper::apply(
        &store,
        &desktop,
        &LocalClock,
        &saved.id,
        saved.revision,
        true,
    )
    .unwrap();
    check("conserve");

    wallpaper::restore(&store, &desktop, false).unwrap();
    assert_eq!(desktop.read().unwrap(), before);
    check("restored");
    assert!(
        source.is_file(),
        "restoration must not remove the user's video"
    );
}

#[test]
#[ignore = "requires tests/native/session.py --observe-playback and GNOME Shell 50"]
fn mutter_plays_daily_switch_with_and_without_fade() {
    use gio::prelude::SettingsExt;

    #[derive(serde::Deserialize)]
    struct Update {
        first: PathBuf,
        second: Option<PathBuf>,
        loaded: bool,
        alpha: Option<f64>,
        at: i64,
    }

    let root = session_root();
    assert_eq!(
        std::env::var("DAYLIGHT_OBSERVE_PLAYBACK").as_deref(),
        Ok("1")
    );
    let store = store(&root);
    let desktop = GnomeDesktop::connect().unwrap();
    let before = desktop.read().unwrap();
    let mut scene = populated(&store, &root);
    let source = root.join("red.avif");
    fs::write(&source, fixture("avif")).unwrap();
    let red = import_image(&store, &source, &AtomicBool::new(false)).unwrap();
    images(&mut scene).slots[0].asset = Some(red.id.clone());
    fs::remove_file(source).unwrap();
    let library = store.library().unwrap();
    let blue = library
        .asset(images(&mut scene).slots[1].asset.as_ref().unwrap())
        .unwrap();
    let (red, blue) = (store.asset_path(&red), store.asset_path(blue));
    let trace = root.join("playback.jsonl");
    let deadline = Instant::now() + Duration::from_secs(12);
    while !trace.is_file() {
        assert!(
            Instant::now() < deadline,
            "The Shell playback probe did not start"
        );
        thread::sleep(Duration::from_millis(100));
    }

    let theme = gio::Settings::new("org.gnome.desktop.interface");
    for fade in [12, 0] {
        theme
            .set_string(
                "color-scheme",
                if fade > 0 { "default" } else { "prefer-dark" },
            )
            .unwrap();
        gio::Settings::sync();
        let wall_time = glib::DateTime::now_local().unwrap();
        let now = (wall_time.hour() * 3600 + wall_time.minute() * 60 + wall_time.second()) as u32;
        let boundary = (now + 16).div_ceil(60) * 60;
        // A minute-aligned switch soon, with long static periods on both sides.
        for (slot, offset) in images(&mut scene).slots.iter_mut().zip([-240, 0, 180, 360]) {
            let minute = ((boundary as i32 + offset).rem_euclid(DAY_SECONDS as i32) / 60) as u16;
            slot.start = minute.try_into().unwrap();
        }
        images(&mut scene).fade_seconds = fade;
        scene = collections::save(&store, scene).unwrap();
        let cursor = fs::metadata(&trace).unwrap().len() as usize;
        wallpaper::apply(
            &store,
            &desktop,
            &LocalClock,
            &scene.id,
            scene.revision,
            true,
        )
        .unwrap();

        let deadline = Instant::now() + Duration::from_secs(u64::from(boundary - now + 7));
        let (seen_red, seen_blend, blue_at) = loop {
            let contents = fs::read(&trace).unwrap();
            let updates = contents[cursor..]
                .split(|&byte| byte == b'\n')
                .filter_map(|line| serde_json::from_slice::<Update>(line).ok());
            let mut seen_red = false;
            let mut seen_blend = false;
            let mut blue_at = None;
            for update in updates.filter(|update| update.loaded) {
                if update.first == red && update.second.is_none() {
                    seen_red = true;
                } else if seen_red && update.first == red && update.second.as_ref() == Some(&blue) {
                    seen_blend |= update
                        .alpha
                        .is_some_and(|alpha| (0.2..=0.8).contains(&alpha));
                } else if seen_red && update.first == blue && update.second.is_none() {
                    blue_at = Some(update.at);
                    break;
                }
            }
            if blue_at.is_some() || Instant::now() >= deadline {
                break (seen_red, seen_blend, blue_at);
            }
            thread::sleep(Duration::from_millis(100));
        };
        wallpaper::restore(&store, &desktop, false).unwrap();
        assert_eq!(desktop.read().unwrap(), before);
        assert!(seen_red, "Mutter never showed the AVIF frame");
        assert_eq!(seen_blend, fade > 0, "Unexpected blend for {fade} seconds");
        let offset_ms = blue_at.expect("Mutter never switched to the JPEG frame")
            - (wall_time.to_unix() + i64::from(boundary - now)) * 1000;
        println!("Mutter received AVIF → JPEG with fade={fade}s; JPEG at {offset_ms:+}ms");
    }
}
