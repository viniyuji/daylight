use daylight::{
    application::{collections, wallpaper},
    domain::{Asset, Format, Phase},
    storage::Store,
};
use std::{fs, io::Write};

fn store(dir: &tempfile::TempDir) -> Store {
    let path = dir.path();
    Store::new(path.join("data"), path.join("state"), path.join("cache"))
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
    scene.slot_mut(Phase::Dawn).asset = Some(asset.id.clone());
    scene.slot_mut(Phase::Day).start = "08:40".parse().unwrap();
    let mut scene = collections::save(&db, scene).unwrap();
    assert_eq!(scene.name, "Coast");
    assert_eq!(scene.revision, 2);
    let copy = collections::duplicate(&db, &scene.id).unwrap();
    assert_ne!(copy.id, scene.id);
    assert_eq!(copy.description, scene.description);
    assert_eq!(copy.slots, scene.slots);

    scene.swap_images(Phase::Dawn, Phase::Day);
    let moved = collections::save(&db, scene).unwrap();
    let reloaded = store(&dir).library().unwrap();
    assert_eq!(*reloaded.collection(&moved.id).unwrap(), moved);
    assert_eq!(
        reloaded
            .collection(&copy.id)
            .unwrap()
            .slot(Phase::Dawn)
            .asset,
        Some(asset.id.clone())
    );
    assert_eq!(moved.slot(Phase::Day).start.to_string(), "08:40");
    assert_eq!(
        fs::read(db.asset_path(&asset)).unwrap(),
        b"example image bytes"
    );
    wallpaper::delete(&db, None, &moved.id, false).unwrap();
    assert_eq!(db.library().unwrap().collections, [copy]);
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

#[test]
fn concurrent_mutations_do_not_lose_collections() {
    let dir = tempfile::tempdir().unwrap();
    let db = store(&dir);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                collections::create(&db).unwrap();
            });
        }
    });
    assert_eq!(db.library().unwrap().collections.len(), 8);
}
