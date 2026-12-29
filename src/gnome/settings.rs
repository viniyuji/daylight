use crate::{
    Error, Result,
    application::ports::{Changes, Desktop, Key, Setting, Settings},
};
use gio::prelude::*;
use std::path::{Path, PathBuf};

const SCHEMA: &str = "org.gnome.desktop.background";

pub struct GnomeDesktop {
    schema: gio::SettingsSchema,
    backend: gio::SettingsBackend,
}

impl GnomeDesktop {
    pub fn connect() -> Result<Self> {
        let backend = gio::SettingsBackend::default();
        if backend.type_().name() != "DConfSettingsBackend" {
            return Err(Error::new(
                "GNOME's dconf settings backend is not available in this session",
            ));
        }
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
            .map_err(|e| Error::from(e).context("No GNOME session bus"))?;
        let owner = bus.call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
            Some(&("org.gnome.Shell",).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            1500,
            gio::Cancellable::NONE,
        )?;
        if owner.get::<(bool,)>() != Some((true,)) {
            return Err(Error::new(
                "No running GNOME Shell was found on the session bus",
            ));
        }
        Self::with_backend(backend)
    }

    /// Explicit backend injection (for example, an isolated memory backend in tests).
    pub fn with_backend(backend: gio::SettingsBackend) -> Result<Self> {
        Ok(Self {
            schema: schema()?,
            backend,
        })
    }

    fn settings(&self) -> gio::Settings {
        gio::Settings::new_full(&self.schema, Some(&self.backend), None)
    }
}

fn schema() -> Result<gio::SettingsSchema> {
    let schema = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup(SCHEMA, true))
        .ok_or_else(|| Error::new("The GNOME desktop background schema is not installed"))?;
    for key in Key::ALL {
        if !schema.has_key(key.name())
            || schema.key(key.name()).value_type() != glib::VariantTy::STRING
        {
            return Err(Error::new(format!(
                "The GNOME schema does not expose {}",
                key.name()
            )));
        }
    }
    Ok(schema)
}

/// Keep the returned object alive to monitor external writes on the UI context.
pub fn watch(callback: impl Fn() + 'static) -> Result<gio::Settings> {
    let settings = gio::Settings::new_full(&schema()?, gio::SettingsBackend::NONE, None);
    settings.connect_changed(None, move |_, key| {
        if Key::ALL.iter().any(|tracked| tracked.name() == key) {
            callback();
        }
    });
    settings.connect_writable_changed(None, |settings, key| {
        // Reading here also keeps the key watched if a policy locks/unlocks it.
        if Key::ALL.iter().any(|tracked| tracked.name() == key) {
            settings.value(key);
        }
    });
    for key in Key::ALL {
        settings.value(key.name());
    }
    Ok(settings)
}

impl Desktop for GnomeDesktop {
    fn read(&self) -> Result<Settings> {
        let settings = self.settings();
        Ok(Settings::from_iter(Key::ALL.map(|key| {
            (
                key,
                Setting {
                    effective: settings.string(key.name()).into(),
                    user: settings
                        .user_value(key.name())
                        .and_then(|value| value.get::<String>()),
                },
            )
        })))
    }

    fn writable(&self, key: Key) -> bool {
        self.settings().is_writable(key.name())
    }

    fn default_value(&self, key: Key) -> Result<String> {
        self.settings()
            .default_value(key.name())
            .and_then(|value| value.get::<String>())
            .ok_or_else(|| Error::new(format!("No GNOME default for {}", key.name())))
    }

    fn commit(&self, changes: &Changes) -> Result<()> {
        let settings = self.settings();
        settings.delay();
        for (key, value) in changes {
            if !settings.is_writable(key.name()) {
                settings.revert();
                return Err(Error::new(format!(
                    "The GNOME setting {} cannot be changed",
                    key.name()
                )));
            }
            if let Some(value) = value {
                if let Err(error) = settings.set_string(key.name(), value) {
                    settings.revert();
                    return Err(Error::new(error.to_string()));
                }
            } else {
                settings.reset(key.name());
            }
        }
        settings.apply();
        gio::Settings::sync();
        Ok(())
    }

    fn wallpaper_uri(&self, path: &Path) -> Result<String> {
        let mime = match path.file_name().and_then(|name| name.to_str()) {
            Some("wallpaper.xml") => "application/xml",
            Some("poster.jpg") => "image/jpeg",
            _ => return Err(Error::new("Unexpected generated wallpaper filename")),
        };
        let file = gio::File::for_path(path);
        let info = file.query_info(
            "standard::content-type",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )?;
        if info.content_type().as_deref() != Some(mime) {
            return Err(Error::new(format!(
                "GNOME would not recognize the generated wallpaper as {mime}"
            )));
        }
        Ok(file.uri().into())
    }

    fn write_video_poster(&self, source: &Path, destination: &Path) -> Result<()> {
        super::poster::write(source, destination)
    }

    fn local_path(&self, value: &str) -> Option<PathBuf> {
        if value.starts_with("file:") {
            gio::File::for_uri(value).path()
        } else {
            let path = Path::new(value);
            path.is_absolute().then(|| path.to_owned())
        }
    }
}
