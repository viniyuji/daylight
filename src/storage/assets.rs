use crate::{
    Error, Result,
    domain::{Asset, Collection, Id, Phase},
    gnome::slideshow::{self, Anchor},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::PathBuf,
};
use tempfile::{Builder, NamedTempFile};

use super::{Store, atomic};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Generation {
    pub id: Id,
    pub collection: Id,
    pub revision: u64,
    pub anchor: Anchor,
    pub offset_seconds: i32,
    pub assets: [Id; 4],
}

impl Store {
    pub fn asset_root(&self) -> PathBuf {
        self.data.join("assets")
    }

    pub fn asset_path(&self, asset: &Asset) -> PathBuf {
        self.asset_root().join(asset.filename())
    }

    pub fn thumbnail_path(&self, id: &Id) -> PathBuf {
        self.cache.join("thumbs").join(format!("{id}.png"))
    }

    pub fn generation_path(&self, id: &Id) -> PathBuf {
        self.data
            .join("generated")
            .join(id.to_string())
            .join("wallpaper.xml")
    }

    pub(crate) fn read_generation(&self, id: &Id) -> Result<Generation> {
        let path = self.generation_path(id).with_file_name("manifest.json");
        let generation: Generation = atomic::read_json(&path)?
            .ok_or_else(|| Error::new("The applied wallpaper manifest is missing"))?;
        if &generation.id != id {
            return Err(Error::new(
                "The applied wallpaper manifest has a different identifier",
            ));
        }
        Ok(generation)
    }

    pub fn stage_image(&self) -> Result<NamedTempFile> {
        atomic::private_dir(&self.data)?;
        let assets = self.asset_root();
        atomic::private_dir(&assets)?;
        Ok(Builder::new().prefix(".import-").tempfile_in(assets)?)
    }

    pub fn commit_image(
        &self,
        image: NamedTempFile,
        asset: Asset,
        thumbnail: &[u8],
    ) -> Result<Asset> {
        self.locked(|| {
            let mut library = self.read_library()?;
            if library.assets.contains_key(&asset.id) {
                return Err(Error::new("Image identifier already exists"));
            }
            self.write_thumbnail(&asset.id, thumbnail)?;
            image.as_file().sync_all()?;
            let path = self.asset_path(&asset);
            image
                .persist_noclobber(&path)
                .map_err(|e| Error::from(e.error).context(path.display()))?;
            atomic::sync_dir(&self.asset_root())?;

            // If persistence fails after the rename, the original must remain readable.
            library.assets.insert(asset.id.clone(), asset.clone());
            self.write_library(&library)?;
            Ok(asset)
        })
    }

    pub fn write_thumbnail(&self, id: &Id, png: &[u8]) -> Result<()> {
        let thumbs = self.cache.join("thumbs");
        atomic::private_dir(&self.cache)?;
        atomic::private_dir(&thumbs)?;
        let mut temp = NamedTempFile::new_in(&thumbs)?;
        temp.write_all(png)?;
        temp.persist(self.thumbnail_path(id)).map_err(|e| e.error)?;
        Ok(())
    }

    /// Publish a complete, immutable directory. The caller holds the library lock.
    pub(crate) fn stage_generation(
        &self,
        collection: &Collection,
        anchor: Anchor,
        offset_seconds: i32,
    ) -> Result<Generation> {
        let library = self.read_library()?;
        let mut assets = Vec::with_capacity(4);
        let mut paths = Vec::with_capacity(4);
        for phase in Phase::ALL {
            let id = collection
                .slot(phase)
                .asset
                .as_ref()
                .ok_or_else(|| Error::new(format!("Choose an image for {}", phase.label())))?;
            assets.push(id.clone());
            paths.push(self.asset_path(library.asset(id)?));
        }
        let paths = paths.try_into().expect("one path per phase");
        let xml = slideshow::render(&collection.cycle()?, anchor, &paths, &self.asset_root())?;
        let generation = Generation {
            id: Self::new_id()?,
            collection: collection.id.clone(),
            revision: collection.revision,
            anchor,
            offset_seconds,
            assets: assets.try_into().expect("one image per phase"),
        };
        self.publish_generation(generation, &xml)
    }

    pub(crate) fn stage_realigned_generation(
        &self,
        mut generation: Generation,
        anchor: Anchor,
        offset_seconds: i32,
    ) -> Result<Generation> {
        let path = self.generation_path(&generation.id);
        let reanchor = || -> Result<Vec<u8>> {
            // The four periods and their managed paths produce well under 1 MiB.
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
            slideshow::reanchor(&xml, generation.anchor, anchor, &self.asset_root())
        };
        let xml = reanchor().map_err(|error| error.context(path.display()))?;
        generation.id = Self::new_id()?;
        generation.anchor = anchor;
        generation.offset_seconds = offset_seconds;
        self.publish_generation(generation, &xml)
    }

    fn publish_generation(&self, generation: Generation, xml: &[u8]) -> Result<Generation> {
        let generated = self.data.join("generated");
        atomic::private_dir(&generated)?;
        let staging = Builder::new().prefix(".staging-").tempdir_in(&generated)?;
        let mut file = NamedTempFile::new_in(staging.path())?;
        file.write_all(xml)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(staging.path().join("wallpaper.xml"))
            .map_err(|e| e.error)?;
        atomic::write_json(&staging.path().join("manifest.json"), &generation)?;
        let final_dir = generated.join(generation.id.to_string());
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
