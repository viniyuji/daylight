use crate::{
    Error, Result,
    domain::{Collection, Id, Library},
};
use std::collections::BTreeSet;

use super::{Store, atomic};

impl Store {
    pub fn library(&self) -> Result<Library> {
        self.locked(|| self.read_library())
    }

    pub(crate) fn read_library(&self) -> Result<Library> {
        let path = self.data.join("library.json");
        let library: Library = atomic::read_json(&path)?.unwrap_or_default();
        if library.schema_version != 1 {
            return Err(Error::new(
                "This library was created by an unsupported Daylight version",
            ));
        }
        let mut ids = BTreeSet::new();
        for collection in &library.collections {
            if !ids.insert(&collection.id)
                || collection.revision == 0
                || collection.name.trim().is_empty()
            {
                return Err(Error::new(
                    "The library contains invalid collection metadata",
                ));
            }
            for slot in &collection.slots {
                if let Some(asset) = &slot.asset {
                    library.asset(asset)?;
                }
            }
        }
        if library
            .assets
            .iter()
            .any(|(id, asset)| id != &asset.id || asset.width == 0 || asset.height == 0)
        {
            return Err(Error::new("The library contains invalid image metadata"));
        }
        Ok(library)
    }

    pub(crate) fn write_library(&self, library: &Library) -> Result<()> {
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
            check(&mut collection, &library)?;
            library.collections.push(collection.clone());
            self.write_library(&library)?;
            Ok(collection)
        })
    }

    pub(crate) fn update_collection(&self, mut collection: Collection) -> Result<Collection> {
        self.locked(|| {
            let mut library = self.read_library()?;
            check(&mut collection, &library)?;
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

fn check(collection: &mut Collection, library: &Library) -> Result<()> {
    let name = collection.name.trim();
    if name.is_empty() {
        return Err(Error::new("Enter a collection name"));
    }
    if name.len() > 512 || collection.description.len() > 8192 {
        return Err(Error::new("The collection name or description is too long"));
    }
    collection.name = name.to_owned();
    collection.cycle()?;
    for slot in &collection.slots {
        if let Some(asset) = &slot.asset {
            library.asset(asset)?;
        }
    }
    Ok(())
}
