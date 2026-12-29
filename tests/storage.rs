use daylight::{
    application::{collections, wallpaper},
    domain::{
        Asset, Collection, CollectionKind, Format, Id, ImageSchedule, Media, Phase, Slot,
        VideoSource,
    },
    storage::Store,
};
use serde_json::{Value, json};
use std::{ffi::OsString, fs, io::Write, os::unix::ffi::OsStringExt, path::PathBuf, sync::Barrier};

fn store(dir: &tempfile::TempDir) -> Store {
    let path = dir.path();
    Store::new(path.join("data"), path.join("state"), path.join("cache"))
}

fn images(collection: &Collection) -> &ImageSchedule {
    let Media::Images(images) = &collection.media else {
        panic!("expected an image collection")
    };
    images
}

fn images_mut(collection: &mut Collection) -> &mut ImageSchedule {
    let Media::Images(images) = &mut collection.media else {
        panic!("expected an image collection")
    };
    images
}

fn video_mut(collection: &mut Collection) -> &mut VideoSource {
    let Media::Video(video) = &mut collection.media else {
        panic!("expected a video collection")
    };
    video
}

#[test]
fn persists_edits_and_duplicates_share_only_immutable_assets() {
    let dir = tempfile::tempdir().unwrap();
    let db = store(&dir);
    let mut scene = collections::create(&db).unwrap();
    let original = dir.path().join("original.png");
    fs::write(&original, b"example image bytes").unwrap();
    let mut staged = db.stage_image().unwrap();
    staged.write_all(&fs::read(&original).unwrap()).unwrap();
    let asset = db
        .commit_image(
            staged,
            Asset {
                id: Store::new_id().unwrap(),
                name: "original.png".into(),
                format: Format::Png,
                width: 64,
                height: 32,
            },
            b"example thumbnail",
        )
        .unwrap();
    fs::remove_file(original).unwrap();
    scene.name = " Coast ".into();
    scene.description = "View of the ocean".into();
    images_mut(&mut scene).slot_mut(Phase::Dawn).asset = Some(asset.id.clone());
    images_mut(&mut scene).slot_mut(Phase::Day).start = "08:40".parse().unwrap();
    let mut scene = collections::save(&db, scene).unwrap();
    assert_eq!(scene.kind(), CollectionKind::Images);
    assert!(!scene.is_complete());
    assert_eq!(scene.name, "Coast");
    assert_eq!(scene.revision, 2);
    let copy = collections::duplicate(&db, &scene.id).unwrap();
    assert_ne!(copy.id, scene.id);
    assert_eq!(copy.description, scene.description);
    assert_eq!(copy.media, scene.media);

    images_mut(&mut scene).swap_images(Phase::Dawn, Phase::Day);
    let moved = collections::save(&db, scene).unwrap();
    let reloaded = store(&dir).library().unwrap();
    assert_eq!(*reloaded.collection(&moved.id).unwrap(), moved);
    assert_eq!(
        images(reloaded.collection(&copy.id).unwrap())
            .slot(Phase::Dawn)
            .asset,
        Some(asset.id.clone())
    );
    assert_eq!(images(&moved).slot(Phase::Day).start.to_string(), "08:40");
    assert_eq!(
        images(&moved).slot(Phase::Day).asset.as_ref(),
        Some(&asset.id)
    );
    assert_eq!(
        fs::read(db.asset_path(&asset)).unwrap(),
        b"example image bytes"
    );
    wallpaper::delete(&db, None, &moved.id, false).unwrap();
    assert_eq!(db.library().unwrap().collections, [copy]);
    assert!(db.asset_path(&asset).is_file());
}

#[test]
fn video_drafts_keep_their_kind_when_duplicated_or_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let db = store(&dir);
    let mut scene = collections::create_with_kind(&db, CollectionKind::Video).unwrap();
    assert!(!scene.is_complete());
    assert_eq!(scene.media, Media::Video(VideoSource::default()));
    assert_eq!(
        collections::duplicate(&db, &scene.id).unwrap().media,
        scene.media
    );
    let video = dir.path().join("evening & night #1.mp4");
    fs::write(&video, b"external video").unwrap();
    video_mut(&mut scene).live_video = Some(video.clone());
    video_mut(&mut scene).play_in_power_saver = false;
    let saved = collections::save(&db, scene).unwrap();
    assert!(saved.is_complete());
    let copy = collections::duplicate(&db, &saved.id).unwrap();
    assert_ne!(copy.id, saved.id);
    assert_eq!(copy.media, saved.media);
    assert!(db.library().unwrap().assets.is_empty());
    wallpaper::delete(&db, None, &copy.id, false).unwrap();
    assert_eq!(fs::read(&video).unwrap(), b"external video");
    fs::remove_file(video).unwrap();
    let mut reloaded = db.library().unwrap().collection(&saved.id).unwrap().clone();
    assert_eq!(reloaded, saved);
    video_mut(&mut reloaded).live_video = None;
    let cleared = collections::save(&db, reloaded).unwrap();
    assert!(cleared.revision > saved.revision);
    assert!(!cleared.is_complete());
    assert_eq!(cleared.kind(), CollectionKind::Video);
    assert_eq!(
        *store(&dir)
            .library()
            .unwrap()
            .collection(&saved.id)
            .unwrap(),
        cleared
    );
}

#[test]
fn invalid_video_paths_and_kind_changes_leave_the_catalog_intact() {
    let dir = tempfile::tempdir().unwrap();
    let db = store(&dir);
    let mut scene = collections::create_with_kind(&db, CollectionKind::Video).unwrap();
    let mut stills = collections::create(&db).unwrap();
    let catalog = db.data_root().join("library.json");
    let before = fs::read(&catalog).unwrap();
    for path in [
        "relative.mp4".into(),
        "https://example.org/clip.mp4".into(),
        "/video/invalid\0name.webm".into(),
        PathBuf::from(OsString::from_vec(b"/video/\xff.webm".to_vec())),
    ] {
        video_mut(&mut scene).live_video = Some(path);
        assert!(collections::save(&db, scene.clone()).is_err());
    }
    scene.media = Media::Images(ImageSchedule::default());
    stills.media = Media::Video(VideoSource::default());
    assert!(collections::save(&db, scene).is_err());
    assert!(collections::save(&db, stills).is_err());
    assert_eq!(fs::read(catalog).unwrap(), before);
}

#[test]
fn refuses_to_replace_unknown_metadata_or_stale_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let db = store(&dir);
    let old = collections::create(&db).unwrap();
    let mut new = old.clone();
    new.name = "Latest".into();
    let saved = collections::save(&db, new).unwrap();
    assert!(collections::save(&db, old).is_err());
    assert_eq!(db.library().unwrap().collections, [saved]);

    let path = db.data_root().join("library.json");
    let future = br#"{"schema_version":99,"collections":[],"assets":{}}"#;
    fs::write(&path, future).unwrap();
    assert!(collections::create(&db).is_err());
    assert_eq!(fs::read(path).unwrap(), future);
}

const STILLS_ID: &str = "11111111111111111111111111111111";
const VIDEO_ID: &str = "22222222222222222222222222222222";
const MIXED_ID: &str = "33333333333333333333333333333333";
const ASSET_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn id(s: &str) -> Id {
    s.to_owned().try_into().unwrap()
}

// Literal v1 fixtures, independent of how today's Collection serializes.
fn legacy(id: &str, name: &str) -> Value {
    json!({
        "id": id, "name": name, "description": "On the coast", "revision": 9,
        "fade_seconds": 37,
        "slots": [
            {"start": 335, "asset": null}, {"start": 491, "asset": null},
            {"start": 1027, "asset": null}, {"start": 23, "asset": null}
        ]
    })
}

fn mixed() -> Value {
    let mut scene = legacy(MIXED_ID, "Harbor");
    scene["live_video"] = json!("/videos/Harbor #1.mp4");
    scene["play_in_power_saver"] = json!(false);
    scene["slots"][0]["asset"] = json!(ASSET_ID);
    scene["slots"][2]["asset"] = json!(ASSET_ID);
    scene
}

fn v1(records: Vec<Value>) -> Value {
    json!({
        "schema_version": 1, "collections": records,
        "assets": {(ASSET_ID): {
            "id": ASSET_ID, "format": "png", "name": "Harbor.png", "width": 64, "height": 32
        }}
    })
}

fn write_catalog(db: &Store, contents: &[u8]) -> PathBuf {
    fs::create_dir_all(db.data_root()).unwrap();
    let catalog = db.data_root().join("library.json");
    fs::write(&catalog, contents).unwrap();
    catalog
}

fn assert_rejected(db: &Store, contents: &[u8]) {
    let path = write_catalog(db, contents);
    assert!(
        db.library().is_err(),
        "accepted {}",
        String::from_utf8_lossy(contents)
    );
    assert!(collections::create(db).is_err());
    assert_eq!(fs::read(path).unwrap(), contents);
}

#[test]
fn v1_migration_preserves_stills_video_and_partial_mixed_schedules() {
    let dir = tempfile::tempdir().unwrap();
    let db = store(&dir);
    let mut stills = legacy(STILLS_ID, "Dunes");
    for slot in stills["slots"].as_array_mut().unwrap() {
        slot["asset"] = json!(ASSET_ID);
    }
    let mut video = legacy(VIDEO_ID, "Waves");
    let path = dir.path().join("Waves.webm");
    fs::write(&path, b"external video").unwrap();
    video["live_video"] = json!(path); // No power option in this version: default to true.
    let mixed = mixed();
    let expected_slots: [Slot; 4] = serde_json::from_value(mixed["slots"].clone()).unwrap();
    let input = v1(vec![stills, video, mixed]);
    let catalog = write_catalog(&db, &serde_json::to_vec(&input).unwrap());
    fs::create_dir_all(db.asset_root()).unwrap();
    let original = db.asset_root().join(format!("{ASSET_ID}.png"));
    fs::write(&original, b"managed original").unwrap();

    let library = db.library().unwrap();
    assert_eq!(library.schema_version, 2);
    assert_eq!(library.collections.len(), 4);
    assert_eq!(
        serde_json::to_value(&library.assets).unwrap(),
        input["assets"]
    );
    let stills = library.collection(&id(STILLS_ID)).unwrap();
    assert_eq!(stills.kind(), CollectionKind::Images);
    assert!(stills.is_complete());
    assert_eq!(stills.name, "Dunes");
    assert_eq!(stills.revision, 9);
    assert_eq!(
        serde_json::to_value(&images(stills).slots).unwrap(),
        input["collections"][0]["slots"]
    );
    let video = library.collection(&id(VIDEO_ID)).unwrap();
    assert_eq!(video.revision, 9);
    assert_eq!(video.name, "Waves");
    assert_eq!(
        video.media,
        Media::Video(VideoSource {
            live_video: Some(path.clone()),
            play_in_power_saver: true
        })
    );
    let primary = library.collection(&id(MIXED_ID)).unwrap();
    assert_eq!(primary.revision, 9);
    assert_eq!(primary.name, "Harbor");
    assert_eq!(primary.description, "On the coast");
    assert_eq!(
        primary.media,
        Media::Video(VideoSource {
            live_video: Some("/videos/Harbor #1.mp4".into()),
            play_in_power_saver: false
        })
    );
    let split = library
        .collections
        .iter()
        .find(|c| c.name == "Harbor (Images)")
        .unwrap();
    assert_ne!(split.id, primary.id);
    assert_eq!(split.description, primary.description);
    assert!(!split.is_complete());
    assert_eq!(images(split).slots, expected_slots);
    assert_eq!(images(split).fade_seconds, 37);

    let saved = fs::read(&catalog).unwrap();
    let wire: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(wire["schema_version"], 2);
    for record in wire["collections"].as_array().unwrap() {
        let is_image = record["kind"] == "images";
        assert!(is_image || record["kind"] == "video");
        assert_eq!(record.get("slots").is_some(), is_image);
        assert_eq!(record.get("fade_seconds").is_some(), is_image);
        assert_eq!(record.get("live_video").is_some(), !is_image);
        assert_eq!(record.get("play_in_power_saver").is_some(), !is_image);
        assert!(record.get("media").is_none());
    }
    assert_eq!(store(&dir).library().unwrap(), library);
    assert_eq!(fs::read(catalog).unwrap(), saved);
    wallpaper::delete(&db, None, &primary.id, false).unwrap();
    assert_eq!(db.library().unwrap().collection(&split.id).unwrap(), split);
    wallpaper::delete(&db, None, &video.id, false).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"external video");
    assert_eq!(fs::read(original).unwrap(), b"managed original");
}

#[test]
fn migration_can_split_a_full_length_unicode_name() {
    let dir = tempfile::tempdir().unwrap();
    let db = store(&dir);
    let mut scene = mixed();
    let name = format!("a{}z", "☀".repeat(170));
    assert_eq!(name.len(), 512);
    scene["name"] = json!(name);
    write_catalog(&db, &serde_json::to_vec(&v1(vec![scene])).unwrap());
    let lib = db.library().unwrap();
    assert_eq!(lib.collection(&id(MIXED_ID)).unwrap().name, name);
    let split = lib
        .collections
        .iter()
        .find(|c| c.kind() == CollectionKind::Images)
        .unwrap();
    let prefix = split.name.strip_suffix(" (Images)").unwrap();
    assert!(name.starts_with(prefix) && prefix.len() > 500 && split.name.len() <= 512);
}

#[test]
fn invalid_legacy_records_never_publish_a_partial_migration() {
    let dir = tempfile::tempdir().unwrap();
    let db = store(&dir);
    let second = legacy(VIDEO_ID, "Second");
    let mut invalid = Vec::new();
    for (field, value) in [
        ("id", json!(MIXED_ID)), // duplicate after an otherwise valid split
        ("name", json!("  ")),
        ("revision", json!(0)),
        ("kind", json!("images")), // a tagged collection is not v1
        ("live_video", json!("relative.mp4")),
        ("slots", json!([])),
    ] {
        let mut record = second.clone();
        record[field] = value;
        invalid.push(record);
    }
    let mut discarded = second.clone();
    discarded["live_video"] = json!("/videos/bad.webm");
    discarded["slots"][1]["start"] = discarded["slots"][0]["start"].clone();
    invalid.push(discarded);
    let mut bad_ref = second;
    bad_ref["slots"][2]["asset"] = json!(STILLS_ID);
    invalid.push(bad_ref);
    for record in invalid {
        assert_rejected(
            &db,
            &serde_json::to_vec(&v1(vec![mixed(), record])).unwrap(),
        );
    }
    let mut bad_asset = v1(vec![mixed()]);
    bad_asset["assets"][ASSET_ID]["width"] = json!(0);
    assert_rejected(&db, &serde_json::to_vec(&bad_asset).unwrap());
    let asset = &v1(vec![])["assets"][ASSET_ID];
    let duplicates = format!(
        r#"{{"schema_version":1,"collections":[],"assets":{{"{ASSET_ID}":{asset},"{ASSET_ID}":{asset}}}}}"#,
    );
    assert_rejected(&db, duplicates.as_bytes());
    assert_rejected(&db, b"{truncated");
}

#[test]
fn v2_rejects_mixed_fields_unknown_tags_and_missing_discriminators() {
    let dir = tempfile::tempdir().unwrap();
    let db = store(&dir);
    collections::create(&db).unwrap();
    collections::create_with_kind(&db, CollectionKind::Video).unwrap();
    let valid: Value =
        serde_json::from_slice(&fs::read(db.data_root().join("library.json")).unwrap()).unwrap();
    assert_eq!(valid["collections"][0]["kind"], "images");
    assert_eq!(valid["collections"][1]["kind"], "video");
    assert_eq!(
        valid["collections"][1].get("live_video"),
        Some(&Value::Null)
    );
    for (index, key, value) in [
        (0, "live_video", Value::Null),
        (0, "play_in_power_saver", json!(true)),
        (1, "slots", valid["collections"][0]["slots"].clone()),
        (1, "fade_seconds", json!(0)),
        (0, "kind", json!("mixed")),
        (1, "live_video", json!("/videos/bad\0clip")),
    ] {
        let mut bad = valid.clone();
        bad["collections"][index][key] = value;
        assert_rejected(&db, &serde_json::to_vec(&bad).unwrap());
    }
    let mut bad = valid;
    bad["collections"][0]
        .as_object_mut()
        .unwrap()
        .remove("kind");
    assert_rejected(&db, &serde_json::to_vec(&bad).unwrap());
}

#[test]
fn concurrent_migration_and_mutations_publish_one_split_and_keep_all_edits() {
    let dir = tempfile::tempdir().unwrap();
    let db = &store(&dir);
    write_catalog(db, &serde_json::to_vec(&v1(vec![mixed()])).unwrap());
    let start = &Barrier::new(8);
    let split_ids = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|i| {
                scope.spawn(move || {
                    start.wait();
                    if i % 2 == 0 {
                        collections::create_with_kind(db, CollectionKind::Video).unwrap();
                    }
                    let lib = db.library().unwrap();
                    let split = lib
                        .collections
                        .iter()
                        .find(|c| c.name == "Harbor (Images)")
                        .unwrap();
                    if i % 2 == 1 {
                        collections::create(db).unwrap();
                    }
                    split.id.clone()
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(split_ids.iter().all(|id| id == &split_ids[0]));
    let lib = db.library().unwrap();
    assert_eq!(lib.collections.len(), 10);
    assert_eq!(
        lib.collections
            .iter()
            .filter(|c| c.kind() == CollectionKind::Video)
            .count(),
        5
    );
}
