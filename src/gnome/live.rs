//! Discover the packaged companion through Shell itself. Merely opening or
//! applying a collection never changes the user's enabled extensions.
use crate::{Error, Result};
use glib::variant::ToVariant;

pub const EXTENSION_UUID: &str = "daylight-live@viniyuji.github.io";
const SERVICE: &str = "org.gnome.Shell.Extensions";
const MIN_LIVE_VERSION: f64 = 4.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExtensionStatus {
    Enabled,
    Disabled,
    Outdated,
    Unavailable,
}

fn call(method: &str, reply_type: &glib::VariantTy) -> Result<glib::Variant> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    bus.call_sync(
        Some(SERVICE),
        "/org/gnome/Shell/Extensions",
        SERVICE,
        method,
        Some(&(EXTENSION_UUID,).to_variant()),
        Some(reply_type),
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
    )
    .map_err(|err| Error::from(err).context("Could not contact GNOME Extensions"))
}

pub fn extension_status() -> Result<ExtensionStatus> {
    if std::env::var_os("XDG_SESSION_TYPE").is_some_and(|session| session != "wayland") {
        return Ok(ExtensionStatus::Unavailable);
    }
    let reply = call("GetExtensionInfo", glib::VariantTy::new("(a{sv})").unwrap())?;
    let info = glib::VariantDict::new(Some(&reply.child_value(0)));
    reported_status(&info)
}

fn reported_status(info: &glib::VariantDict) -> Result<ExtensionStatus> {
    // Shell serializes its numeric ExtensionState as a D-Bus double. Its
    // separate `enabled` preference can be true even for an errored extension.
    match info.lookup::<f64>("state").ok().flatten() {
        Some(1.0 | 2.0 | 6.0)
            if info
                .lookup::<f64>("version")
                .ok()
                .flatten()
                .is_some_and(|version| version < MIN_LIVE_VERSION) =>
        {
            // Version 3 added all monitors but did not repaint the full scaled frame.
            Ok(ExtensionStatus::Outdated)
        }
        Some(1.0) => Ok(ExtensionStatus::Enabled),
        Some(2.0 | 6.0) if info.lookup::<bool>("canChange").ok().flatten() == Some(true) => {
            Ok(ExtensionStatus::Disabled)
        }
        Some(2.0 | 6.0) => Err(Error::new(
            "GNOME has disabled changes to extensions. Check the master switch in GNOME Extensions.",
        )),
        Some(3.0) => Err(Error::new(format!(
            "The live wallpaper extension reported an error: {}",
            info.lookup::<String>("error")
                .ok()
                .flatten()
                .unwrap_or_default()
        ))),
        Some(4.0) => Err(Error::new(
            "The live wallpaper extension is incompatible with this GNOME Shell version.",
        )),
        _ => Ok(ExtensionStatus::Unavailable),
    }
}

/// Request activation of this extension only, never the global extensions switch.
pub fn enable_extension() -> Result<()> {
    match extension_status()? {
        ExtensionStatus::Enabled => return Ok(()),
        ExtensionStatus::Outdated => {
            return Err(Error::new(
                "GNOME is using an older Daylight Live extension. Update the extension, then log out and back in.",
            ));
        }
        ExtensionStatus::Unavailable => {
            return Err(Error::new("GNOME does not see the Daylight Live extension"));
        }
        ExtensionStatus::Disabled => {}
    }
    let reply = call("EnableExtension", glib::VariantTy::new("(b)").unwrap())?;
    if reply.get::<(bool,)>() == Some((true,)) {
        Ok(())
    } else {
        Err(Error::new(
            "GNOME declined to enable the Daylight Live extension",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_extensions_need_updating_for_edge_to_edge_playback() {
        let info = glib::VariantDict::new(None);
        assert_eq!(
            reported_status(&info).unwrap(),
            ExtensionStatus::Unavailable
        );
        info.insert("state", 1.0f64);
        for version in [1.0, 2.0, 3.0] {
            info.insert("version", version);
            assert_eq!(reported_status(&info).unwrap(), ExtensionStatus::Outdated);
        }
        info.insert("version", MIN_LIVE_VERSION);
        assert_eq!(reported_status(&info).unwrap(), ExtensionStatus::Enabled);
    }
}
