use super::{Store, atomic};
use crate::{
    Error, Result,
    domain::{Collection, Cycle, Id, ImageSchedule, Library, Phase, VideoSource},
    gnome::slideshow::{self, Anchor},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use tempfile::Builder;

const SLIDESHOW: &str = "wallpaper.xml";
const POSTER: &str = "poster.jpg";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Generation {
    pub id: Id,
    pub collection: Id,
    pub revision: u64,
    #[serde(flatten)]
    pub media: PublishedMedia,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum PublishedMedia {
    Images(PublishedSchedule),
    Video {
        live_video: PathBuf,
        play_in_power_saver: bool,
    },
    // An already-applied 0.1/0.2 XML must keep its exact contents and optional live
    // layer when realigned. Applying a collection never creates this variant.
    #[serde(untagged)]
    Legacy {
        #[serde(flatten)]
        schedule: PublishedSchedule,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        live_video: Option<PathBuf>,
        #[serde(default = "VideoSource::default_play_in_power_saver")]
        play_in_power_saver: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishedSchedule {
    pub anchor: Anchor,
    pub offset_seconds: i32,
    pub assets: [Id; 4],
}

impl Generation {
    pub fn schedule(&self) -> Option<&PublishedSchedule> {
        match &self.media {
            PublishedMedia::Images(schedule) | PublishedMedia::Legacy { schedule, .. } => {
                Some(schedule)
            }
            PublishedMedia::Video { .. } => None,
        }
    }

    fn filename(&self) -> &'static str {
        match self.media {
            PublishedMedia::Video { .. } => POSTER,
            _ => SLIDESHOW,
        }
    }
}

impl Store {
    fn generation_dir(&self, id: &Id) -> PathBuf {
        self.data.join("generated").join(id.to_string())
    }

    /// Path to the XML for a scheduled (including legacy) generation.
    pub fn generation_path(&self, id: &Id) -> PathBuf {
        self.generation_dir(id).join(SLIDESHOW)
    }

    pub(crate) fn wallpaper_path(&self, generation: &Generation) -> PathBuf {
        self.generation_dir(&generation.id)
            .join(generation.filename())
    }

    pub(crate) fn read_generation(&self, id: &Id) -> Result<Generation> {
        let path = self.generation_dir(id).join("manifest.json");
        let generation: Generation = atomic::read_json(&path)?
            .ok_or_else(|| Error::new("The applied wallpaper manifest is missing"))?;
        if &generation.id != id {
            return Err(Error::new(
                "The applied wallpaper manifest has a different identifier",
            ));
        }
        Ok(generation)
    }

    pub(crate) fn stage_images(
        &self,
        collection: &Collection,
        images: &ImageSchedule,
        library: &Library,
        cycle: &Cycle,
        (anchor, offset_seconds): (Anchor, i32),
    ) -> Result<Generation> {
        let mut assets = Vec::with_capacity(4);
        let mut paths = Vec::with_capacity(4);
        for phase in Phase::ALL {
            let id = images
                .slot(phase)
                .asset
                .as_ref()
                .ok_or_else(|| Error::new(format!("Choose an image for {}", phase.label())))?;
            paths.push(self.asset_path(library.asset(id)?));
            assets.push(id.clone());
        }
        let paths = paths.try_into().expect("one path per phase");
        let xml = slideshow::render(cycle, anchor, &paths, &self.asset_root())?;
        self.publish_generation(
            Generation {
                id: Self::new_id()?,
                collection: collection.id.clone(),
                revision: collection.revision,
                media: PublishedMedia::Images(PublishedSchedule {
                    anchor,
                    offset_seconds,
                    assets: assets.try_into().expect("one image per phase"),
                }),
            },
            |path| Ok(fs::write(path, &xml)?),
        )
    }

    pub(crate) fn stage_video(
        &self,
        collection: &Collection,
        video: &VideoSource,
        write_poster: impl FnOnce(&Path, &Path) -> Result<()>,
    ) -> Result<Generation> {
        let source = video
            .live_video
            .as_ref()
            .ok_or_else(|| Error::new("Choose a video to apply this collection"))?;
        self.publish_generation(
            Generation {
                id: Self::new_id()?,
                collection: collection.id.clone(),
                revision: collection.revision,
                media: PublishedMedia::Video {
                    live_video: source.clone(),
                    play_in_power_saver: video.play_in_power_saver,
                },
            },
            |path| write_poster(source, path),
        )
    }

    pub(crate) fn stage_realigned_generation(
        &self,
        mut generation: Generation,
        anchor: Anchor,
        offset_seconds: i32,
    ) -> Result<Generation> {
        let schedule = match &mut generation.media {
            PublishedMedia::Images(schedule) | PublishedMedia::Legacy { schedule, .. } => schedule,
            PublishedMedia::Video { .. } => {
                return Err(Error::new("A video collection has no schedule to realign"));
            }
        };
        let path = self.generation_path(&generation.id);
        let reanchor = || -> Result<Vec<u8>> {
            const MAX_XML: u64 = 1024 * 1024;
            if !path.symlink_metadata()?.is_file() {
                return Err(Error::new("Expected a regular managed slideshow"));
            }
            let mut xml = Vec::new();
            fs::File::open(&path)?
                .take(MAX_XML + 1)
                .read_to_end(&mut xml)?;
            if xml.len() as u64 > MAX_XML {
                return Err(Error::new("The applied slideshow is too large"));
            }
            slideshow::reanchor(&xml, schedule.anchor, anchor, &self.asset_root())
        };
        let xml = reanchor().map_err(|error| error.context(path.display()))?;
        schedule.anchor = anchor;
        schedule.offset_seconds = offset_seconds;
        generation.id = Self::new_id()?;
        self.publish_generation(generation, |path| Ok(fs::write(path, &xml)?))
    }

    // Publish the manifest and its GNOME wallpaper together. On decode/write failure
    // the private staging directory is discarded and neither desktop URI is changed.
    fn publish_generation(
        &self,
        generation: Generation,
        write: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Generation> {
        let generated = self.data.join("generated");
        atomic::private_dir(&generated)?;
        let staging = Builder::new().prefix(".staging-").tempdir_in(&generated)?;
        let path = staging.path().join(generation.filename());
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)?;
        write(&path)?;
        fs::File::open(&path)?.sync_all()?;
        atomic::write_json(&staging.path().join("manifest.json"), &generation)?;
        let final_dir = self.generation_dir(&generation.id);
        match final_dir.symlink_metadata() {
            Ok(_) => return Err(Error::new("Generation identifier already exists")),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        fs::rename(staging.path(), &final_dir)?;
        atomic::sync_dir(&generated)?;
        Ok(generation)
    }
}
