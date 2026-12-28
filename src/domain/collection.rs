use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};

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
pub struct Slot {
    pub start: TimeOfDay,
    pub asset: Option<Id>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub id: Id,
    pub name: String,
    pub description: String,
    pub revision: u64,
    pub fade_seconds: u32,
    // The positions, not the wall-clock ordering, are Dawn, Day, Dusk, Night.
    pub slots: [Slot; 4],
}

impl Collection {
    pub fn new(id: Id) -> Self {
        Self {
            id,
            name: "Untitled Collection".into(),
            description: String::new(),
            revision: 1,
            fade_seconds: 60,
            slots: [6 * 60, 8 * 60, 18 * 60, 20 * 60].map(|minutes| Slot {
                start: TimeOfDay::try_from(minutes).expect("constant default hour"),
                asset: None,
            }),
        }
    }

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
pub struct Library {
    pub schema_version: u32,
    pub collections: Vec<Collection>,
    pub assets: BTreeMap<Id, Asset>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            schema_version: 1,
            collections: Vec::new(),
            assets: BTreeMap::new(),
        }
    }
}

impl Library {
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
