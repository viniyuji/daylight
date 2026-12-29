mod assets;
mod atomic;
mod generation;
mod library;
mod session;

use crate::{Error, Result, domain::Id};
use std::{
    env,
    fs::{File, OpenOptions},
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

pub use generation::{Generation, PublishedMedia, PublishedSchedule};

#[derive(Clone, Debug)]
pub struct Store {
    data: PathBuf,
    state: PathBuf,
    cache: PathBuf,
}

impl Store {
    pub fn from_xdg() -> Result<Self> {
        let home = env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        let base = |var, fallback| {
            env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| home.as_ref().map(|home| home.join(fallback)))
                .map(|path| path.join("daylight"))
                .ok_or_else(|| {
                    Error::new("No absolute XDG directory or home directory is available")
                })
        };
        Ok(Self::new(
            base("XDG_DATA_HOME", ".local/share")?,
            base("XDG_STATE_HOME", ".local/state")?,
            base("XDG_CACHE_HOME", ".cache")?,
        ))
    }

    pub fn new(data: PathBuf, state: PathBuf, cache: PathBuf) -> Self {
        Self { data, state, cache }
    }

    pub(crate) fn locked<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        atomic::private_dir(&self.data)?;
        let lockfile = self.data.join("library.lock");
        atomic::check_regular_if_present(&lockfile)?;
        let lock = OpenOptions::new()
            .mode(0o600)
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lockfile)
            .map_err(|e| Error::from(e).context(lockfile.display()))?;
        lock.lock()
            .map_err(|e| Error::from(e).context("Could not lock the library"))?;
        f()
    }

    pub fn new_id() -> Result<Id> {
        let mut bytes = [0; 16];
        File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        let mut hex = String::with_capacity(32);
        for b in bytes {
            use std::fmt::Write;
            write!(hex, "{b:02x}").expect("writing to a String does not fail");
        }
        Id::try_from(hex)
    }

    pub fn data_root(&self) -> &Path {
        &self.data
    }
}
