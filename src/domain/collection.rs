use crate::{Error, Result};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::{collections::BTreeMap, fmt, path::PathBuf};

use super::{Cycle, TimeOfDay};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Id(String);

impl TryFrom<String> for Id {
    type Error = Error;

    fn try_from(value: String) -> Result<Self> {
        if value.len() == 32
            && value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            Ok(Self(value))
        } else {
            Err(Error::new("Invalid Daylight identifier"))
        }
    }
}

impl From<Id> for String {
    fn from(id: Id) -> Self {
        id.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Dawn,
    Day,
    Dusk,
    Night,
}

impl Phase {
    pub const ALL: [Self; 4] = [Self::Dawn, Self::Day, Self::Dusk, Self::Night];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Dawn => "Dawn",
            Self::Day => "Day",
            Self::Dusk => "Dusk",
            Self::Night => "Night",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Jpeg,
    Png,
    Webp,
    Avif,
}

impl Format {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Avif => "avif",
        }
    }

    pub fn from_mime_type(mime: &str) -> Option<Self> {
        Some(match mime {
            "image/jpeg" => Self::Jpeg,
            "image/png" => Self::Png,
            "image/webp" => Self::Webp,
            "image/avif" => Self::Avif,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub id: Id,
    pub format: Format,
    pub name: String,
    pub width: u32,
    pub height: u32,
}

impl Asset {
    pub fn filename(&self) -> String {
        format!("{}.{}", self.id, self.format.extension())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    pub start: TimeOfDay,
    pub asset: Option<Id>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CollectionKind {
    Images,
    Video,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub id: Id,
    pub name: String,
    pub description: String,
    pub revision: u64,
    #[serde(flatten)]
    pub media: Media,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Media {
    Images(ImageSchedule),
    Video(VideoSource),
}

impl Collection {
    pub fn new(id: Id) -> Self {
        Self::new_with_kind(id, CollectionKind::Images)
    }

    pub fn new_with_kind(id: Id, kind: CollectionKind) -> Self {
        Self {
            id,
            name: "Untitled Collection".into(),
            description: String::new(),
            revision: 1,
            media: match kind {
                CollectionKind::Images => Media::Images(ImageSchedule::default()),
                CollectionKind::Video => Media::Video(VideoSource::default()),
            },
        }
    }

    pub fn kind(&self) -> CollectionKind {
        match self.media {
            Media::Images(_) => CollectionKind::Images,
            Media::Video(_) => CollectionKind::Video,
        }
    }

    /// Whether all required sources are assigned, independent of file availability.
    pub fn is_complete(&self) -> bool {
        match &self.media {
            Media::Images(images) => images.slots.iter().all(|slot| slot.asset.is_some()),
            Media::Video(video) => video.live_video.is_some(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageSchedule {
    // The positions, not the wall-clock ordering, are Dawn, Day, Dusk, Night.
    pub slots: [Slot; 4],
    pub fade_seconds: u32,
}

impl Default for ImageSchedule {
    fn default() -> Self {
        Self {
            slots: [6 * 60, 8 * 60, 18 * 60, 20 * 60].map(|minutes| Slot {
                start: TimeOfDay::try_from(minutes).expect("constant default hour"),
                asset: None,
            }),
            fade_seconds: 60,
        }
    }
}

impl ImageSchedule {
    pub fn slot(&self, phase: Phase) -> &Slot {
        &self.slots[phase.index()]
    }

    pub fn slot_mut(&mut self, phase: Phase) -> &mut Slot {
        &mut self.slots[phase.index()]
    }

    pub fn swap_images(&mut self, a: Phase, b: Phase) {
        let a_image = self.slot_mut(a).asset.take();
        let b_image = self.slot_mut(b).asset.take();
        if a == b {
            self.slot_mut(a).asset = a_image;
        } else {
            self.slot_mut(a).asset = b_image;
            self.slot_mut(b).asset = a_image;
        }
    }

    pub fn cycle(&self) -> Result<Cycle> {
        Cycle::new(
            self.slots.each_ref().map(|slot| slot.start),
            self.fade_seconds,
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideoSource {
    /// External local file, never copied or deleted by Daylight.
    pub live_video: Option<PathBuf>,
    pub play_in_power_saver: bool,
}

impl Default for VideoSource {
    fn default() -> Self {
        Self {
            live_video: None,
            play_in_power_saver: Self::default_play_in_power_saver(),
        }
    }
}

impl VideoSource {
    pub(crate) const fn default_play_in_power_saver() -> bool {
        true
    }

    pub(crate) fn check_video_reference(&self) -> Result<()> {
        // A moved file must not make its collection unreadable or prevent relinking it.
        if self.live_video.as_ref().is_some_and(|path| {
            !path.is_absolute() || path.to_str().is_none_or(|name| name.contains('\0'))
        }) {
            return Err(Error::new(
                "Choose a local video with an absolute UTF-8 path",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub schema_version: u32,
    pub collections: Vec<Collection>,
    #[serde(deserialize_with = "deserialize_assets")]
    pub assets: BTreeMap<Id, Asset>,
}

// A normal map would silently discard an entry if an on-disk ID occurred twice.
pub(crate) fn deserialize_assets<'de, D>(
    deserializer: D,
) -> std::result::Result<BTreeMap<Id, Asset>, D::Error>
where
    D: Deserializer<'de>,
{
    struct Assets;

    impl<'de> de::Visitor<'de> for Assets {
        type Value = BTreeMap<Id, Asset>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a map of unique image identifiers to assets")
        }

        fn visit_map<A: de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut assets = BTreeMap::new();
            while let Some((id, asset)) = map.next_entry()? {
                if assets.insert(id, asset).is_some() {
                    return Err(de::Error::custom("Duplicate image identifier"));
                }
            }
            Ok(assets)
        }
    }

    deserializer.deserialize_map(Assets)
}

impl Default for Library {
    fn default() -> Self {
        Self {
            schema_version: Self::SCHEMA_VERSION,
            collections: Vec::new(),
            assets: BTreeMap::new(),
        }
    }
}

impl Library {
    pub(crate) const SCHEMA_VERSION: u32 = 2;

    pub fn collection(&self, id: &Id) -> Result<&Collection> {
        self.collections
            .iter()
            .find(|collection| &collection.id == id)
            .ok_or_else(|| Error::new("This collection no longer exists"))
    }

    pub fn asset(&self, id: &Id) -> Result<&Asset> {
        self.assets
            .get(id)
            .ok_or_else(|| Error::new("An image is missing from the library"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_completeness_requires_every_phase() {
        let id = Id::try_from("0".repeat(32)).unwrap();
        let mut collection = Collection::new(id.clone());
        for phase in Phase::ALL {
            assert!(!collection.is_complete());
            let Media::Images(images) = &mut collection.media else {
                panic!("Collection::new must create an image collection")
            };
            images.slot_mut(phase).asset = Some(id.clone());
        }
        assert!(collection.is_complete());
    }
}
