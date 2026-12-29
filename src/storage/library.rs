mod migration;

use crate::{
    Error, Result,
    domain::{Collection, Id, Library, Media},
};
use serde::{Deserialize, de::DeserializeOwned};
use std::{collections::BTreeSet, path::Path};

use super::{Store, atomic};

const MAX_NAME_BYTES: usize = 512;

#[derive(Deserialize)]
struct Version {
    schema_version: u32,
}

fn unsupported() -> Error {
    Error::new("This library was created by an unsupported Daylight version")
}

fn read_catalog<T: DeserializeOwned>(path: &Path) -> Result<T> {
    atomic::read_json(path)?.ok_or_else(|| Error::new("The library disappeared while loading"))
}

impl Store {
    pub fn library(&self) -> Result<Library> {
        self.locked(|| self.read_library())
    }

    // The caller holds the library lock across version detection, validation and publication.
    pub(crate) fn read_library(&self) -> Result<Library> {
        let path = self.data.join("library.json");
        let Some(version) = atomic::read_json::<Version>(&path)? else {
            return Ok(Library::default());
        };
        match version.schema_version {
            Library::SCHEMA_VERSION => {
                let library = read_catalog(&path)?;
                validate(&library)?;
                Ok(library)
            }
            1 => {
                let legacy: migration::LegacyLibrary = read_catalog(&path)?;
                let library = legacy.upgrade()?;
                self.write_library(&library)?;
                Ok(library)
            }
            _ => Err(unsupported()),
        }
    }

    pub(crate) fn write_library(&self, library: &Library) -> Result<()> {
        validate(library)?;
        atomic::write_json(&self.data.join("library.json"), library)
    }

    pub(crate) fn insert_collection(&self, mut collection: Collection) -> Result<Collection> {
        self.locked(|| {
            let mut library = self.read_library()?;
            if library
                .collections
                .iter()
                .any(|saved| saved.id == collection.id)
            {
                return Err(Error::new("Collection identifier already exists"));
            }
            collection.name = collection.name.trim().to_owned();
            library.collections.push(collection.clone());
            self.write_library(&library)?;
            Ok(collection)
        })
    }

    pub(crate) fn update_collection(&self, mut collection: Collection) -> Result<Collection> {
        self.locked(|| {
            let mut library = self.read_library()?;
            collection.name = collection.name.trim().to_owned();
            let existing = library
                .collections
                .iter_mut()
                .find(|saved| saved.id == collection.id)
                .ok_or_else(|| Error::new("This collection no longer exists"))?;
            if existing.revision != collection.revision {
                return Err(Error::new(
                    "This collection changed on disk. Reload it before saving",
                ));
            }
            if existing.kind() != collection.kind() {
                return Err(Error::new(
                    "A collection's media type cannot be changed after creation",
                ));
            }
            if existing != &collection {
                collection.revision = collection
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| Error::new("Collection revision limit reached"))?;
                *existing = collection.clone();
                self.write_library(&library)?;
            }
            Ok(collection)
        })
    }

    // Called with the library lock and after checking wallpaper ownership.
    pub(crate) fn remove_collection(&self, id: &Id) -> Result<()> {
        let mut library = self.read_library()?;
        library.collection(id)?;
        library
            .collections
            .retain(|collection| &collection.id != id);
        self.write_library(&library)
    }
}

fn validate(library: &Library) -> Result<()> {
    if library.schema_version != Library::SCHEMA_VERSION {
        return Err(unsupported());
    }
    if library
        .assets
        .iter()
        .any(|(id, asset)| id != &asset.id || asset.width == 0 || asset.height == 0)
    {
        return Err(Error::new("The library contains invalid image metadata"));
    }
    let mut ids = BTreeSet::new();
    for collection in &library.collections {
        if !ids.insert(&collection.id) || collection.revision == 0 {
            return Err(Error::new(
                "The library contains invalid collection metadata",
            ));
        }
        if collection.name.trim().is_empty() {
            return Err(Error::new("Enter a collection name"));
        }
        if collection.name.len() > MAX_NAME_BYTES || collection.description.len() > 8192 {
            return Err(Error::new("The collection name or description is too long"));
        }
        match &collection.media {
            Media::Images(images) => {
                images.cycle()?;
                for id in images.slots.iter().filter_map(|slot| slot.asset.as_ref()) {
                    library.asset(id)?;
                }
            }
            Media::Video(video) => video.check_video_reference()?,
        }
    }
    Ok(())
}
