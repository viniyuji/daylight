use crate::{Result, domain::TimeOfDay, gnome::slideshow::Anchor};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Key {
    PictureUri,
    PictureUriDark,
    PictureOptions,
}

impl Key {
    pub const URIS: [Self; 2] = [Self::PictureUri, Self::PictureUriDark];
    pub const ALL: [Self; 3] = [Self::PictureUri, Self::PictureUriDark, Self::PictureOptions];

    pub const fn name(self) -> &'static str {
        match self {
            Self::PictureUri => "picture-uri",
            Self::PictureUriDark => "picture-uri-dark",
            Self::PictureOptions => "picture-options",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub effective: String,
    pub user: Option<String>,
}

impl Setting {
    pub fn explicit(value: String) -> Self {
        Self {
            effective: value.clone(),
            user: Some(value),
        }
    }
}

pub type Settings = BTreeMap<Key, Setting>;
pub type Changes = BTreeMap<Key, Option<String>>;

/// A synchronous port called by a worker, never by GTK's main context.
pub trait Desktop {
    fn read(&self) -> Result<Settings>;
    fn writable(&self, key: Key) -> bool;
    fn default_value(&self, key: Key) -> Result<String>;
    fn commit(&self, changes: &Changes) -> Result<()>;
    fn wallpaper_uri(&self, path: &Path) -> Result<String>;
    /// Decode one frame without playing audio or opening a window. Only used for video.
    fn write_video_poster(&self, source: &Path, destination: &Path) -> Result<()>;
    fn local_path(&self, value: &str) -> Option<PathBuf>;
}

pub trait Clock {
    fn anchor(&self, start: TimeOfDay) -> Result<(Anchor, i32)>;
    fn offset(&self) -> Result<i32>;
}
