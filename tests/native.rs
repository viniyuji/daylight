#![cfg(feature = "desktop")]

use daylight::{
    application::{
        collections,
        ports::{Desktop, Key},
        wallpaper,
    },
    domain::{Collection, DAY_SECONDS, Format},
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
    for (slot, (name, ext)) in collection.slots.iter_mut().zip([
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
        scene.fade_seconds = fade;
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
    let collection = populated(&store, &root);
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
        collection.fade_seconds,
    );
    wallpaper::restore(&store, &desktop, false).unwrap();
    assert_eq!(desktop.read().unwrap(), before);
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
    scene.slots[0].asset = Some(red.id.clone());
    fs::remove_file(source).unwrap();
    let library = store.library().unwrap();
    let blue = library
        .asset(scene.slots[1].asset.as_ref().unwrap())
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
        for (slot, offset) in scene.slots.iter_mut().zip([-240, 0, 180, 360]) {
            let minute = ((boundary as i32 + offset).rem_euclid(DAY_SECONDS as i32) / 60) as u16;
            slot.start = minute.try_into().unwrap();
        }
        scene.fade_seconds = fade;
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
