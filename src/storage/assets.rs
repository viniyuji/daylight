use crate::{
    Error, Result,
    domain::{Asset, Id},
};
use std::{io::Write, path::PathBuf};
use tempfile::{Builder, NamedTempFile};

use super::{Store, atomic};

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
}
