"""Minimal power-profiles-daemon stand-in, exclusively on the private test bus."""

import os
from pathlib import Path

from gi.repository import Gio, GLib


assert os.environ["DBUS_SYSTEM_BUS_ADDRESS"] == os.environ["DBUS_SESSION_BUS_ADDRESS"]
assert Path(os.environ["DAYLIGHT_PRIVATE_DCONF_ROOT"]) / "dconf-profile" == Path(os.environ["DCONF_PROFILE"])
iface = "org.freedesktop.UPower.PowerProfiles"
path = "/org/freedesktop/UPower/PowerProfiles"
xml = f"""<node><interface name="{iface}">
<property name="ActiveProfile" type="s" access="readwrite"/>
<property name="Profiles" type="aa{{sv}}" access="read"/>
</interface></node>"""
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
profile = "power-saver"


def get_property(_bus, _sender, _path, _iface, key):
    if key == "Profiles":
        return GLib.Variant("aa{sv}", [
            {"Profile": GLib.Variant("s", name)} for name in ("balanced", "power-saver")
        ])
    return GLib.Variant("s", profile)


def set_property(_bus, _sender, _path, _iface, key, value):
    global profile
    if key != "ActiveProfile" or value.unpack() not in ("balanced", "power-saver"):
        return False
    profile = value.unpack()
    bus.emit_signal(None, path, "org.freedesktop.DBus.Properties", "PropertiesChanged",
                    GLib.Variant("(sa{sv}as)", (iface, {key: value}, [])))
    return True


node = Gio.DBusNodeInfo.new_for_xml(xml)
bus.register_object(path, node.interfaces[0], None, get_property, set_property)
Gio.bus_own_name_on_connection(bus, iface, Gio.BusNameOwnerFlags.NONE, None, None)
GLib.MainLoop().run()
