pub mod application;
pub mod domain;
pub mod gnome;
pub mod storage;

#[cfg(feature = "desktop")]
pub mod images;

use std::fmt;

pub const APP_ID: &str = "io.github.viniyuji.Daylight";

#[derive(Debug)]
pub struct Error(String);

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }

    pub fn context(self, context: impl fmt::Display) -> Self {
        Self(format!("{context}: {self}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl From<quick_xml::Error> for Error {
    fn from(error: quick_xml::Error) -> Self {
        Self::new(error.to_string())
    }
}

#[cfg(feature = "desktop")]
impl From<glib::Error> for Error {
    fn from(error: glib::Error) -> Self {
        Self::new(error.to_string())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
