use crate::{
    Error, Result,
    domain::{Id, Media},
    storage::{Generation, Store},
};
use serde::{Deserialize, Serialize};

use super::ports::{Changes, Clock, Desktop, Key, Setting, Settings};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Active {
    pub collection: Id,
    pub revision: u64,
    pub generation: Id,
    // Older activations contain an integer here. Videos have no local-time anchor.
    offset_seconds: Option<i32>,
    original: Settings,
    last: Settings,
}

impl Active {
    fn owns(&self, key: Key, now: &Settings) -> bool {
        self.last
            .get(&key)
            .is_some_and(|last| now.get(&key) == Some(last))
    }

    fn owns_any(&self, now: &Settings) -> bool {
        self.last.keys().any(|key| self.owns(*key, now))
    }

    fn intact(&self, now: &Settings) -> bool {
        self.last.keys().all(|key| self.owns(*key, now))
    }

    fn validate(&self) -> bool {
        self.revision > 0
            && Key::URIS.iter().all(|key| self.last.contains_key(key))
            && self.last.keys().eq(self.original.keys())
            && self
                .last
                .values()
                .all(|value| value.user.as_ref() == Some(&value.effective))
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Pending {
    before: Settings,
    changes: Changes,
    next: Option<Active>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Session {
    pub schema_version: u32,
    active: Option<Active>,
    pending: Option<Pending>,
    #[serde(default)]
    interrupted: bool,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            schema_version: 1,
            active: None,
            pending: None,
            interrupted: false,
        }
    }
}

impl Session {
    fn intact_activation(&self, now: &Settings) -> Option<&Active> {
        self.active
            .as_ref()
            .filter(|active| !self.interrupted && active.intact(now))
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self
            .active
            .as_ref()
            .is_some_and(|active| !active.validate())
            || self.pending.as_ref().is_some_and(|pending| {
                pending.changes.is_empty()
                    || pending
                        .changes
                        .keys()
                        .any(|key| !pending.before.contains_key(key))
                    || pending
                        .next
                        .as_ref()
                        .is_some_and(|active| !active.validate())
            })
        {
            return Err(Error::new("Wallpaper recovery metadata is invalid"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Status {
    pub active: Option<Active>,
    pub external_change: bool,
    pub interrupted: bool,
    pub restorable: bool,
    pub hidden: bool,
    pub needs_realign: bool,
    pub unavailable: Option<String>,
}

pub fn status(store: &Store, desktop: &dyn Desktop, clock: &dyn Clock) -> Result<Status> {
    store.locked(|| {
        let now = read(desktop)?;
        let mut session = store.read_session()?;
        recover(store, &mut session, &now)?;
        let active = session.active;
        let external_change = active.as_ref().is_some_and(|a| !a.intact(&now));
        let hidden = now[&Key::PictureOptions].effective == "none";
        let needs_realign = match active.as_ref().and_then(|a| a.offset_seconds) {
            Some(offset) if !external_change => offset != clock.offset()?,
            _ => false,
        };
        let unavailable = if Key::URIS.iter().any(|key| !desktop.writable(*key)) {
            Some("The GNOME wallpaper settings are locked".into())
        } else if hidden && !desktop.writable(Key::PictureOptions) {
            Some("The wallpaper is hidden and the GNOME adjustment setting is locked".into())
        } else {
            None
        };
        Ok(Status {
            restorable: active.as_ref().is_some_and(|a| a.owns_any(&now)),
            needs_realign,
            active,
            external_change,
            interrupted: session.interrupted,
            hidden,
            unavailable,
        })
    })
}

pub fn status_unavailable(store: &Store, reason: impl Into<String>) -> Result<Status> {
    store.locked(|| {
        let session = store.read_session()?;
        Ok(Status {
            active: session.active,
            external_change: false,
            interrupted: session.interrupted || session.pending.is_some(),
            restorable: false,
            hidden: false,
            needs_realign: false,
            unavailable: Some(reason.into()),
        })
    })
}

pub fn apply(
    store: &Store,
    desktop: &dyn Desktop,
    clock: &dyn Clock,
    id: &Id,
    expected_revision: u64,
    enable_zoom: bool,
) -> Result<()> {
    store.locked(|| {
        let library = store.read_library()?;
        let collection = library.collection(id)?;
        if collection.revision != expected_revision {
            return Err(Error::new(
                "The saved collection changed. Reload it before applying",
            ));
        }
        let now = read(desktop)?;
        let mut session = store.read_session()?;
        recover(store, &mut session, &now)?;
        let hidden = now[&Key::PictureOptions].effective == "none";
        if hidden && !enable_zoom {
            return Err(Error::new(
                "GNOME is set to hide the wallpaper. Choose Apply with Zoom to enable it",
            ));
        }
        for key in Key::URIS
            .into_iter()
            .chain(hidden.then_some(Key::PictureOptions))
        {
            ensure_writable(desktop, key)?;
        }

        let generation = match &collection.media {
            Media::Images(images) => {
                let cycle = images.cycle()?;
                let stamp = clock.anchor(cycle.periods()[0].start)?;
                store.stage_images(collection, images, &library, &cycle, stamp)?
            }
            Media::Video(video) => {
                store.stage_video(collection, video, |source, destination| {
                    desktop.write_video_poster(source, destination)
                })?
            }
        };
        activate_generation(store, desktop, &mut session, now, generation, hidden)
    })
}

pub fn realign(
    store: &Store,
    desktop: &dyn Desktop,
    clock: &dyn Clock,
    id: &Id,
    revision: u64,
) -> Result<()> {
    store.locked(|| {
        let now = read(desktop)?;
        let mut session = store.read_session()?;
        recover(store, &mut session, &now)?;
        let active = session
            .intact_activation(&now)
            .filter(|active| &active.collection == id && active.revision == revision)
            .ok_or_else(|| Error::new("The applied wallpaper changed before realignment"))?;
        if now[&Key::PictureOptions].effective == "none" {
            return Err(Error::new("GNOME is set to hide the wallpaper"));
        }
        for key in Key::URIS {
            ensure_writable(desktop, key)?;
        }

        let generation = store.read_generation(&active.generation)?;
        let schedule = generation
            .schedule()
            .ok_or_else(|| Error::new("A video collection has no schedule to realign"))?;
        if generation.collection != active.collection
            || generation.revision != active.revision
            || Some(schedule.offset_seconds) != active.offset_seconds
        {
            return Err(Error::new(
                "The applied wallpaper manifest does not match the activation",
            ));
        }
        let (anchor, offset) = clock.anchor(schedule.anchor.time_of_day()?)?;
        let generation = store.stage_realigned_generation(generation, anchor, offset)?;
        activate_generation(store, desktop, &mut session, now, generation, false)
    })
}

fn activate_generation(
    store: &Store,
    desktop: &dyn Desktop,
    session: &mut Session,
    before: Settings,
    generation: Generation,
    set_zoom: bool,
) -> Result<()> {
    let uri = desktop.wallpaper_uri(&store.wallpaper_path(&generation))?;
    let mut changes = Changes::from_iter(Key::URIS.map(|key| (key, Some(uri.clone()))));
    if set_zoom {
        changes.insert(Key::PictureOptions, Some("zoom".into()));
    }
    let previous = session.intact_activation(&before);
    let mut original = previous.map(|a| a.original.clone()).unwrap_or_default();
    let mut last = previous.map(|a| a.last.clone()).unwrap_or_default();
    for (key, value) in &changes {
        original.entry(*key).or_insert_with(|| before[key].clone());
        last.insert(
            *key,
            Setting::explicit(value.clone().expect("activation writes explicit values")),
        );
    }
    let offset_seconds = generation.schedule().map(|s| s.offset_seconds);
    let next = Active {
        collection: generation.collection,
        revision: generation.revision,
        generation: generation.id,
        offset_seconds,
        original,
        last,
    };
    execute(
        store,
        desktop,
        session,
        Pending {
            before,
            changes,
            next: Some(next),
        },
    )
}

pub fn restore(store: &Store, desktop: &dyn Desktop, allow_partial: bool) -> Result<()> {
    store.locked(|| {
        let now = read(desktop)?;
        let mut session = store.read_session()?;
        recover(store, &mut session, &now)?;
        restore_locked(store, desktop, &mut session, now, allow_partial)
    })
}

fn restore_locked(
    store: &Store,
    desktop: &dyn Desktop,
    session: &mut Session,
    now: Settings,
    allow_partial: bool,
) -> Result<()> {
    let active = session
        .active
        .as_ref()
        .ok_or_else(|| Error::new("There is no previous wallpaper to restore"))?;
    if !active.intact(&now) && !allow_partial {
        return Err(Error::new(
            "The wallpaper changed outside Daylight. Only unchanged settings can be restored",
        ));
    }
    let mut changes = Changes::new();
    for (key, prior) in &active.original {
        if !active.owns(*key, &now) {
            continue;
        }
        ensure_writable(desktop, *key)?;
        if Key::URIS.contains(key) {
            let uri = match &prior.user {
                Some(value) => value.clone(),
                None => desktop.default_value(*key)?,
            };
            if let Some(path) = desktop.local_path(&uri)
                && (!path.is_file() || std::fs::File::open(&path).is_err())
            {
                return Err(Error::new(format!(
                    "The previous wallpaper is not readable: {}",
                    path.display()
                )));
            }
        }
        changes.insert(*key, prior.user.clone());
    }
    if changes.is_empty() {
        return Err(Error::new(
            "There are no unchanged wallpaper settings to restore",
        ));
    }
    execute(
        store,
        desktop,
        session,
        Pending {
            before: now,
            changes,
            next: None,
        },
    )
}

pub fn delete(
    store: &Store,
    desktop: Option<&dyn Desktop>,
    id: &Id,
    restore_first: bool,
) -> Result<()> {
    store.locked(|| {
        let mut session = store.read_session()?;
        if let Some(desktop) = desktop {
            let now = read(desktop)?;
            recover(store, &mut session, &now)?;
            if let Some(active) = session.active.as_ref().filter(|a| &a.collection == id) {
                if active.owns_any(&now) {
                    if !restore_first {
                        return Err(Error::new(
                            "Daylight still manages settings for this collection. Use Restore & Delete",
                        ));
                    }
                    restore_locked(store, desktop, &mut session, now, true)?;
                } else {
                    // Nothing to write to GNOME. Release the snapshot before removing its collection.
                    session.active = None;
                    session.interrupted = false;
                    store.write_session(&session)?;
                }
            }
        } else if session.pending.is_some()
            || session.active.as_ref().is_some_and(|a| &a.collection == id)
        {
            return Err(Error::new(
                "Daylight cannot check the current GNOME wallpaper",
            ));
        }
        store.remove_collection(id)
    })
}

fn read(desktop: &dyn Desktop) -> Result<Settings> {
    let settings = desktop.read()?;
    if Key::ALL.iter().all(|key| settings.contains_key(key)) {
        Ok(settings)
    } else {
        Err(Error::new(
            "The desktop does not expose all required wallpaper settings",
        ))
    }
}

fn ensure_writable(desktop: &dyn Desktop, key: Key) -> Result<()> {
    if desktop.writable(key) {
        Ok(())
    } else {
        Err(Error::new(format!(
            "The GNOME setting {} cannot be changed",
            key.name()
        )))
    }
}

#[derive(Eq, PartialEq)]
enum Recovery {
    None,
    Committed,
    NotCommitted,
    Conflict,
}

fn execute(
    store: &Store,
    desktop: &dyn Desktop,
    session: &mut Session,
    pending: Pending,
) -> Result<()> {
    session.pending = Some(pending);
    store.write_session(session)?;
    let pending = session.pending.as_ref().expect("transaction was journaled");
    let write = (|| {
        if read(desktop)? != pending.before {
            return Err(Error::new(
                "GNOME settings changed before Daylight could write them",
            ));
        }
        for key in pending.changes.keys() {
            ensure_writable(desktop, *key)?;
        }
        desktop.commit(&pending.changes)
    })();

    let after =
        read(desktop).map_err(|error| error.context("Wallpaper update could not be confirmed"))?;
    match recover(store, session, &after)? {
        Recovery::Committed => Ok(()),
        Recovery::Conflict => Err(Error::new(
            "The wallpaper changed during the operation. Daylight did not overwrite the conflicting settings again",
        )),
        _ => write.and(Err(Error::new(
            "GNOME did not commit the wallpaper settings",
        ))),
    }
}

fn recover(store: &Store, session: &mut Session, actual: &Settings) -> Result<Recovery> {
    let Some(pending) = session.pending.take() else {
        return Ok(Recovery::None);
    };
    let target_matches = |key: &Key, value: &Option<String>| {
        actual.get(key).is_some_and(|current| match value {
            Some(value) => current.user.as_ref() == Some(value) && &current.effective == value,
            None => current.user.is_none(),
        })
    };
    let outcome = if pending
        .changes
        .iter()
        .all(|(key, value)| target_matches(key, value))
    {
        session.active = pending.next;
        session.interrupted = false;
        Recovery::Committed
    } else if pending
        .changes
        .keys()
        .all(|key| actual.get(key) == pending.before.get(key))
    {
        Recovery::NotCommitted
    } else {
        // Even if both URIs changed externally, the attempted write may still own the fit.
        if let Some(next) = pending.next
            && pending
                .changes
                .iter()
                .any(|(key, value)| target_matches(key, value))
        {
            session.active = Some(next);
        }
        session.interrupted = true;
        Recovery::Conflict
    };
    store.write_session(session)?;
    Ok(outcome)
}
