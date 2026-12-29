use crate::{
    Result,
    domain::{Asset, Collection, Id, ImageSchedule, Library, Media, Slot, VideoSource, collection},
    storage::Store,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use super::{MAX_NAME_BYTES, unsupported};

// Keep the old wire format separate: in v1 both a schedule and a video could be present.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LegacyLibrary {
    schema_version: u32,
    collections: Vec<LegacyCollection>,
    #[serde(deserialize_with = "collection::deserialize_assets")]
    assets: BTreeMap<Id, Asset>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LegacyCollection {
    id: Id,
    name: String,
    description: String,
    revision: u64,
    slots: [Slot; 4],
    fade_seconds: u32,
    live_video: Option<PathBuf>,
    #[serde(default = "VideoSource::default_play_in_power_saver")]
    play_in_power_saver: bool,
}

impl LegacyLibrary {
    pub(super) fn upgrade(self) -> Result<Library> {
        if self.schema_version != 1 {
            return Err(unsupported());
        }
        let mut ids: BTreeSet<_> = self.collections.iter().map(|old| old.id.clone()).collect();
        let mut library = Library {
            assets: self.assets,
            ..Library::default()
        };
        for old in self.collections {
            let images = ImageSchedule {
                slots: old.slots,
                fade_seconds: old.fade_seconds,
            };
            let (media, split) = if let Some(path) = old.live_video {
                let split = if images.slots.iter().any(|slot| slot.asset.is_some()) {
                    let suffix = " (Images)";
                    let end = old.name.floor_char_boundary(MAX_NAME_BYTES - suffix.len());
                    Some(Collection {
                        id: fresh_id(&mut ids)?,
                        name: format!("{}{suffix}", &old.name[..end]),
                        description: old.description.clone(),
                        revision: 1,
                        media: Media::Images(images),
                    })
                } else {
                    // This schedule won't be in v2; don't silently drop an invalid v1 record.
                    images.cycle()?;
                    None
                };
                let video = VideoSource {
                    live_video: Some(path),
                    play_in_power_saver: old.play_in_power_saver,
                };
                (Media::Video(video), split)
            } else {
                (Media::Images(images), None)
            };
            library.collections.push(Collection {
                id: old.id,
                name: old.name,
                description: old.description,
                revision: old.revision,
                media,
            });
            library.collections.extend(split);
        }
        Ok(library)
    }
}

fn fresh_id(reserved: &mut BTreeSet<Id>) -> Result<Id> {
    loop {
        let id = Store::new_id()?;
        if reserved.insert(id.clone()) {
            return Ok(id);
        }
    }
}
