use crate::{Error, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, DirBuilder, File},
    io::{BufReader, ErrorKind, Read, Write},
    os::unix::fs::DirBuilderExt,
    path::Path,
};
use tempfile::NamedTempFile;

pub(super) fn private_dir(path: &Path) -> Result<()> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(path)
                .map_err(|e| Error::from(e).context(path.display()))?;
            if let Some(parent) = path.parent() {
                sync_dir(parent)?;
            }
            path.symlink_metadata()?
        }
        Err(e) => return Err(Error::from(e).context(path.display())),
    };
    if !meta.is_dir() {
        return Err(Error::new(format!(
            "Not a managed directory: {}",
            path.display()
        )));
    }
    Ok(())
}

pub(super) fn sync_dir(path: &Path) -> Result<()> {
    File::open(path)?
        .sync_all()
        .map_err(|e| Error::from(e).context(path.display()))
}

pub(super) fn check_regular_if_present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(Error::new(format!(
            "Not a regular managed file: {}",
            path.display()
        ))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(Error::from(e).context(path.display())),
    }
}

pub(super) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    if !check_regular_if_present(path)? {
        return Ok(None);
    }
    let read = || -> Result<T> {
        let file = File::open(path)?;
        if file.metadata()?.len() > LIMIT {
            return Err(Error::new("This metadata file is too large"));
        }
        Ok(serde_json::from_reader(BufReader::new(
            file.take(LIMIT + 1),
        ))?)
    };
    read().map(Some).map_err(|e| e.context(path.display()))
}

pub(super) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let write = || -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| Error::new("Metadata has no parent directory"))?;
        private_dir(parent)?;
        let mut file = NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut file, value)?;
        file.write_all(b"\n")?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|e| e.error)?;
        sync_dir(parent)
    };
    write().map_err(|e| e.context(path.display()))
}
