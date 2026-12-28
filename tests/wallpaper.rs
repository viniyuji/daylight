use daylight::{
    Error, Result,
    application::{
        collections,
        ports::{Changes, Clock, Desktop, Key, Setting, Settings},
        wallpaper,
    },
    domain::{Asset, Collection, Format, Phase, TimeOfDay},
    gnome::slideshow::{Anchor, validate},
    storage::{Generation, Store},
};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq)]
enum Commit {
    Normal,
    Unconfirmed,
    Partial,
    Rejected,
}

struct FakeDesktop {
    current: RefCell<Settings>,
    defaults: Settings,
    blocked: Cell<Option<Key>>,
    mode: Cell<Commit>,
    fail_read: Cell<bool>,
    writes: Cell<u32>,
}

impl FakeDesktop {
    fn new() -> Self {
        let defaults = Settings::from([
            (
                Key::PictureUri,
                Setting {
                    effective: "default:light".into(),
                    user: None,
                },
            ),
            (
                Key::PictureUriDark,
                Setting {
                    effective: "default:dark".into(),
                    user: None,
                },
            ),
            (
                Key::PictureOptions,
                Setting {
                    effective: "zoom".into(),
                    user: None,
                },
            ),
        ]);
        let mut current = defaults.clone();
        current.insert(Key::PictureUriDark, Setting::explicit("user:dark".into()));
        Self {
            current: current.into(),
            defaults,
            blocked: None.into(),
            mode: Commit::Normal.into(),
            fail_read: false.into(),
            writes: 0.into(),
        }
    }

    fn external(&self, key: Key, value: &str) {
        self.current
            .borrow_mut()
            .insert(key, Setting::explicit(value.into()));
    }
}

impl Desktop for FakeDesktop {
    fn read(&self) -> Result<Settings> {
        if self.fail_read.replace(false) {
            Err(Error::new("temporary read failure"))
        } else {
            Ok(self.current.borrow().clone())
        }
    }
    fn writable(&self, key: Key) -> bool {
        self.blocked.get() != Some(key)
    }
    fn default_value(&self, key: Key) -> Result<String> {
        Ok(self.defaults[&key].effective.clone())
    }
    fn commit(&self, changes: &Changes) -> Result<()> {
        let mode = self.mode.get();
        self.writes.set(self.writes.get() + 1);
        if mode == Commit::Rejected {
            return Err(Error::new("backend rejected the batch"));
        }
        for (key, value) in changes {
            let value = value
                .clone()
                .map(Setting::explicit)
                .unwrap_or_else(|| self.defaults[key].clone());
            self.current.borrow_mut().insert(*key, value);
            if mode == Commit::Partial {
                return Err(Error::new("partial write"));
            }
        }
        if mode == Commit::Unconfirmed {
            self.fail_read.set(true);
        }
        Ok(())
    }
    fn slideshow_uri(&self, path: &Path) -> Result<String> {
        Ok(format!("file://{}", path.display()))
    }
    fn local_path(&self, value: &str) -> Option<PathBuf> {
        value.strip_prefix("file://").map(PathBuf::from)
    }
}

struct FakeClock {
    offset: Cell<i32>,
    day: Cell<i32>,
}

impl Clock for FakeClock {
    fn anchor(&self, start: TimeOfDay) -> Result<(Anchor, i32)> {
        Ok((
            Anchor {
                year: 2026,
                month: 12,
                day: self.day.get(),
                hour: start.hour().into(),
                minute: start.minute().into(),
                second: 0,
            },
            self.offset.get(),
        ))
    }
    fn offset(&self) -> Result<i32> {
        Ok(self.offset.get())
    }
}

fn setup() -> (tempfile::TempDir, Store, Collection, FakeDesktop, FakeClock) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(
        dir.path().join("data"),
        dir.path().join("state"),
        dir.path().join("cache"),
    );
    let mut scene = collections::create(&store).unwrap();
    let mut file = store.stage_image().unwrap();
    file.write_all(b"slideshow fixture").unwrap();
    let asset = store
        .commit_image(
            file,
            Asset {
                id: Store::new_id().unwrap(),
                name: "example".into(),
                format: Format::Png,
                width: 10,
                height: 10,
            },
            b"thumbnail fixture",
        )
        .unwrap();
    for slot in &mut scene.slots {
        slot.asset = Some(asset.id.clone());
    }
    let scene = collections::save(&store, scene).unwrap();
    (
        dir,
        store,
        scene,
        FakeDesktop::new(),
        FakeClock {
            offset: Cell::new(-10_800),
            day: Cell::new(28),
        },
    )
}

fn apply(
    store: &Store,
    desktop: &FakeDesktop,
    clock: &FakeClock,
    scene: &Collection,
) -> Result<()> {
    wallpaper::apply(store, desktop, clock, &scene.id, scene.revision, false)
}

#[test]
fn applying_a_then_b_restores_explicit_and_unset_values() {
    let (_dir, store, scene, desktop, clock) = setup();
    let previous = desktop.read().unwrap();
    apply(&store, &desktop, &clock, &scene).unwrap();
    let a = desktop.read().unwrap();
    assert_eq!(a[&Key::PictureUri], a[&Key::PictureUriDark]);
    let published = desktop.local_path(&a[&Key::PictureUri].effective).unwrap();
    assert!(published.is_file());
    assert!(wallpaper::delete(&store, Some(&desktop), &scene.id, false).is_err());
    let copy = collections::duplicate(&store, &scene.id).unwrap();
    apply(&store, &desktop, &clock, &copy).unwrap();
    assert_ne!(
        a[&Key::PictureUri],
        desktop.read().unwrap()[&Key::PictureUri]
    );
    wallpaper::restore(&store, &desktop, false).unwrap();
    assert_eq!(desktop.read().unwrap(), previous);
    assert!(published.is_file(), "do not erase published wallpaper data");
    assert!(
        wallpaper::status(&store, &desktop, &clock)
            .unwrap()
            .active
            .is_none()
    );
}

#[test]
fn discovers_external_override_and_restores_only_the_unmodified_key() {
    let (_dir, store, scene, desktop, clock) = setup();
    apply(&store, &desktop, &clock, &scene).unwrap();
    desktop.external(Key::PictureUriDark, "user:external");
    let status = wallpaper::status(&store, &desktop, &clock).unwrap();
    assert!(status.external_change && status.restorable);
    assert!(wallpaper::restore(&store, &desktop, false).is_err());
    wallpaper::restore(&store, &desktop, true).unwrap();
    let after = desktop.read().unwrap();
    assert_eq!(after[&Key::PictureUri], desktop.defaults[&Key::PictureUri]);
    assert_eq!(after[&Key::PictureUriDark].effective, "user:external");
}

#[test]
fn delete_restores_only_the_fit_when_both_wallpapers_changed() {
    let (_dir, store, scene, desktop, clock) = setup();
    desktop.external(Key::PictureOptions, "none");
    wallpaper::apply(&store, &desktop, &clock, &scene.id, scene.revision, true).unwrap();
    desktop.external(Key::PictureUri, "user:new-light");
    desktop.external(Key::PictureUriDark, "user:new-dark");
    let mut expected = desktop.read().unwrap();
    assert!(
        wallpaper::status(&store, &desktop, &clock)
            .unwrap()
            .restorable
    );

    assert!(wallpaper::delete(&store, Some(&desktop), &scene.id, false).is_err());
    desktop.blocked.set(Some(Key::PictureOptions));
    assert!(wallpaper::delete(&store, Some(&desktop), &scene.id, true).is_err());
    assert_eq!(
        store.library().unwrap().collection(&scene.id).unwrap(),
        &scene
    );
    assert_eq!(desktop.read().unwrap(), expected);
    assert!(
        wallpaper::status(&store, &desktop, &clock)
            .unwrap()
            .restorable
    );

    desktop.blocked.set(None);
    wallpaper::delete(&store, Some(&desktop), &scene.id, true).unwrap();
    expected.insert(Key::PictureOptions, Setting::explicit("none".into()));
    assert_eq!(desktop.read().unwrap(), expected);
    assert!(store.library().unwrap().collections.is_empty());
    let status = wallpaper::status(&store, &desktop, &clock).unwrap();
    assert!(status.active.is_none() && !status.restorable && !status.interrupted);
}

#[test]
fn delete_releases_only_the_target_session_without_writing_overrides() {
    let (_dir, store, scene, desktop, clock) = setup();
    let other = collections::duplicate(&store, &scene.id).unwrap();
    apply(&store, &desktop, &clock, &scene).unwrap();
    desktop.external(Key::PictureUri, "user:new-light");
    desktop.external(Key::PictureUriDark, "user:new-dark");
    let expected = desktop.read().unwrap();
    let writes = desktop.writes.get();

    wallpaper::delete(&store, Some(&desktop), &other.id, false).unwrap();
    let status = wallpaper::status(&store, &desktop, &clock).unwrap();
    assert_eq!(status.active.unwrap().collection, scene.id);
    assert!(!status.restorable);
    wallpaper::delete(&store, Some(&desktop), &scene.id, false).unwrap();
    assert!(
        wallpaper::status(&store, &desktop, &clock)
            .unwrap()
            .active
            .is_none()
    );
    assert!(store.library().unwrap().collections.is_empty());
    assert_eq!(desktop.writes.get(), writes);
    assert_eq!(desktop.read().unwrap(), expected);
}

#[test]
fn delete_recovers_an_unconfirmed_activation_with_only_fit_still_owned() {
    let (_dir, store, scene, desktop, clock) = setup();
    desktop.external(Key::PictureOptions, "none");
    desktop.mode.set(Commit::Unconfirmed);
    assert!(wallpaper::apply(&store, &desktop, &clock, &scene.id, scene.revision, true).is_err());
    desktop.external(Key::PictureUri, "user:new-light");
    desktop.external(Key::PictureUriDark, "user:new-dark");
    desktop.mode.set(Commit::Normal);
    let mut expected = desktop.read().unwrap();
    expected.insert(Key::PictureOptions, Setting::explicit("none".into()));

    wallpaper::delete(&store, Some(&desktop), &scene.id, true).unwrap();
    assert_eq!(desktop.read().unwrap(), expected);
    let status = wallpaper::status(&store, &desktop, &clock).unwrap();
    assert!(status.active.is_none() && !status.interrupted);
}

#[test]
fn pending_commit_is_reconciled_without_rewriting_settings() {
    let (_dir, store, scene, desktop, clock) = setup();
    desktop.mode.set(Commit::Unconfirmed);
    assert!(apply(&store, &desktop, &clock, &scene).is_err());
    assert_eq!(desktop.writes.get(), 1);
    assert_eq!(
        wallpaper::status(&store, &desktop, &clock)
            .unwrap()
            .active
            .unwrap()
            .collection,
        scene.id
    );
    assert_eq!(desktop.writes.get(), 1);
}

#[test]
fn partial_commit_is_recoverable_without_undoing_external_preferences() {
    let (_dir, store, scene, desktop, clock) = setup();
    let previous = desktop.read().unwrap();
    desktop.mode.set(Commit::Partial);
    assert!(apply(&store, &desktop, &clock, &scene).is_err());
    let status = wallpaper::status(&store, &desktop, &clock).unwrap();
    assert!(status.interrupted && status.external_change && status.restorable);
    assert_eq!(desktop.writes.get(), 1);
    desktop.mode.set(Commit::Normal);
    wallpaper::restore(&store, &desktop, true).unwrap();
    assert_eq!(desktop.read().unwrap(), previous);
}

#[test]
fn locked_or_rejected_writes_never_mark_the_collection_active() {
    let (_dir, store, scene, desktop, clock) = setup();
    let previous = desktop.read().unwrap();
    desktop.blocked.set(Some(Key::PictureUriDark));
    assert!(apply(&store, &desktop, &clock, &scene).is_err());
    assert_eq!(desktop.writes.get(), 0);
    desktop.blocked.set(None);
    desktop.mode.set(Commit::Rejected);
    assert!(apply(&store, &desktop, &clock, &scene).is_err());
    assert!(
        wallpaper::status(&store, &desktop, &clock)
            .unwrap()
            .active
            .is_none()
    );
    assert_eq!(desktop.read().unwrap(), previous);
}

#[test]
fn zoom_is_opt_in_and_a_new_offset_flags_realign() {
    let (_dir, store, scene, desktop, clock) = setup();
    desktop.external(Key::PictureOptions, "none");
    assert!(apply(&store, &desktop, &clock, &scene).is_err());
    wallpaper::apply(&store, &desktop, &clock, &scene.id, scene.revision, true).unwrap();
    clock.offset.set(-7200);
    assert!(
        wallpaper::status(&store, &desktop, &clock)
            .unwrap()
            .needs_realign
    );
    wallpaper::realign(&store, &desktop, &clock, &scene.id, scene.revision).unwrap();
    assert!(
        !wallpaper::status(&store, &desktop, &clock)
            .unwrap()
            .needs_realign
    );
    wallpaper::restore(&store, &desktop, false).unwrap();
    assert_eq!(
        desktop.read().unwrap()[&Key::PictureOptions].effective,
        "none"
    );
}

#[test]
fn realign_keeps_the_applied_revision_after_saving_new_edits() {
    let (_dir, store, scene, desktop, clock) = setup();
    let previous = desktop.read().unwrap();
    apply(&store, &desktop, &clock, &scene).unwrap();
    let initial = wallpaper::status(&store, &desktop, &clock)
        .unwrap()
        .active
        .unwrap();
    let old_xml_path = store.generation_path(&initial.generation);
    let old_xml = fs::read_to_string(&old_xml_path).unwrap();
    let old_manifest: Generation =
        serde_json::from_slice(&fs::read(old_xml_path.with_file_name("manifest.json")).unwrap())
            .unwrap();
    let mut edited = scene.clone();
    edited.name = "Edited collection".into();
    edited.fade_seconds = 0;
    edited.slot_mut(Phase::Dawn).start = "04:30".parse().unwrap();
    edited.slot_mut(Phase::Dawn).asset = None;
    let saved = collections::save(&store, edited).unwrap();
    assert!(saved.revision > initial.revision);
    clock.offset.set(-7200);
    clock.day.set(29);
    assert!(
        wallpaper::status(&store, &desktop, &clock)
            .unwrap()
            .needs_realign
    );

    wallpaper::realign(&store, &desktop, &clock, &scene.id, initial.revision).unwrap();

    let status = wallpaper::status(&store, &desktop, &clock).unwrap();
    assert!(!status.needs_realign && !status.external_change);
    let active = status.active.unwrap();
    assert_eq!(active.collection, scene.id);
    assert_eq!(active.revision, initial.revision);
    assert_ne!(active.generation, initial.generation);
    let xml_path = store.generation_path(&active.generation);
    let xml = fs::read_to_string(&xml_path).unwrap();
    validate(xml.as_bytes()).unwrap();
    assert_eq!(fs::read_to_string(&old_xml_path).unwrap(), old_xml);
    assert_eq!(xml, old_xml.replacen("<day>28</day>", "<day>29</day>", 1));
    let manifest: Generation =
        serde_json::from_slice(&fs::read(xml_path.with_file_name("manifest.json")).unwrap())
            .unwrap();
    assert_eq!(manifest.revision, initial.revision);
    assert_eq!(manifest.assets, old_manifest.assets);
    assert_eq!(
        manifest.anchor,
        Anchor {
            day: 29,
            ..old_manifest.anchor
        }
    );
    assert_eq!(manifest.offset_seconds, clock.offset.get());
    let new_uri = Setting::explicit(desktop.slideshow_uri(&xml_path).unwrap());
    let current = desktop.read().unwrap();
    for key in Key::URIS {
        assert_eq!(current[&key], new_uri);
    }
    assert_eq!(
        store.library().unwrap().collection(&scene.id).unwrap(),
        &saved
    );
    wallpaper::restore(&store, &desktop, false).unwrap();
    assert_eq!(desktop.read().unwrap(), previous);
}

#[test]
fn realign_keeps_settings_if_the_applied_xml_is_unavailable() {
    let (_dir, store, scene, desktop, clock) = setup();
    apply(&store, &desktop, &clock, &scene).unwrap();
    let active = wallpaper::status(&store, &desktop, &clock)
        .unwrap()
        .active
        .unwrap();
    fs::remove_file(store.generation_path(&active.generation)).unwrap();
    clock.offset.set(-7200);
    let current = desktop.read().unwrap();
    let writes = desktop.writes.get();

    assert!(wallpaper::realign(&store, &desktop, &clock, &scene.id, scene.revision).is_err());
    assert_eq!(desktop.read().unwrap(), current);
    assert_eq!(desktop.writes.get(), writes);
    let status = wallpaper::status(&store, &desktop, &clock).unwrap();
    assert_eq!(status.active.unwrap().generation, active.generation);
}

#[test]
fn realign_does_not_replace_an_external_wallpaper() {
    let (_dir, store, scene, desktop, clock) = setup();
    apply(&store, &desktop, &clock, &scene).unwrap();
    desktop.external(Key::PictureUriDark, "user:new-dark");
    clock.offset.set(-7200);
    let current = desktop.read().unwrap();
    let writes = desktop.writes.get();

    assert!(wallpaper::realign(&store, &desktop, &clock, &scene.id, scene.revision).is_err());
    assert_eq!(desktop.read().unwrap(), current);
    assert_eq!(desktop.writes.get(), writes);
}
