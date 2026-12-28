"""Exercise the GTK editor through its accessibility actions on a disposable desktop."""

import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib


ROOT = Path(os.environ["DAYLIGHT_PRIVATE_DCONF_ROOT"])
assert os.environ["DCONF_PROFILE"] == str(ROOT / "dconf-profile")
LIBRARY = Path(os.environ["XDG_DATA_HOME"]) / "daylight/library.json"


def walk(node):
    yield node
    for i in range(node.get_child_count()):
        child = node.get_child_at_index(i)
        if child is not None:
            yield from walk(child)


def find(root, name, role=None):
    for node in walk(root):
        labels = (node.get_name(), node.get_description())
        if name in labels and (role is None or node.get_role_name() == role):
            return node


def wait_for(predicate, description):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        try:
            if result := predicate():
                return result
        except (FileNotFoundError, GLib.Error):
            pass
        time.sleep(0.10)
    raise AssertionError(f"Timed out: {description}")


def activate(node):
    action = node.get_action_iface()
    assert action and action.get_n_actions() and action.do_action(0), node.get_name()


def enabled(node):
    return node and node.get_state_set().contains(Atspi.StateType.SENSITIVE)


def choose_file(node):
    while parent := node.get_parent():
        selection = parent.get_selection_iface()
        if selection and selection.select_child(node.get_index_in_parent()):
            return
        node = parent
    raise AssertionError("The GTK chooser did not expose a selectable file row")


def collection_names():
    return [c["name"] for c in json.loads(LIBRARY.read_text())["collections"]]


def exercise(app, images):
    def button(name):
        return wait_for(
            lambda: node if enabled(node := find(app, name, "button")) else None, name,
        )

    bus = Gio.bus_get_sync(Gio.BusType.SESSION)

    def window_action(name):
        # GTK exports the same actions used by the menu, without needing a
        # Wayland pointer serial to show the menu popup in a headless session.
        bus.call_sync(
            "io.github.viniyuji.Daylight", "/io/github/viniyuji/Daylight/window/1",
            "org.gtk.Actions", "Activate", GLib.Variant("(sava{sv})", (name, [], {})),
            None, Gio.DBusCallFlags.NONE, 3000, None,
        )

    def edit(name, value):
        field = wait_for(lambda: find(app, name, "text"), name)
        assert field.get_editable_text_iface().set_text_contents(value)

    activate(button("New Collection"))
    wait_for(lambda: collection_names() == ["Untitled Collection"], "new collection")
    edit("Name", "GTK Smoke Test")
    edit("Description", "Saved through GTK")
    activate(button("Save"))
    wait_for(lambda: collection_names() == ["GTK Smoke Test"], "saved collection")
    assert json.loads(LIBRARY.read_text())["collections"][0]["description"] == "Saved through GTK"

    window_action("duplicate")
    wait_for(
        lambda: collection_names() == ["GTK Smoke Test", "Copy of GTK Smoke Test"],
        "duplicated collection",
    )
    window_action("delete")
    activate(button("Delete Collection"))
    wait_for(lambda: collection_names() == ["GTK Smoke Test"], "deleted duplicate")
    print("GTK created, edited, duplicated and deleted a collection", flush=True)

    activate(button("Import Images…"))
    # GNOME may host the chooser in a separate process via the portal.
    desktop = Atspi.get_desktop(0)
    chooser = wait_for(lambda: find(desktop, "Import Images"), "file chooser")

    def file_row(path):
        return find(chooser, f"{path.name}. File", "table cell") or find(chooser, path.name)

    if not file_row(images[0]):
        home = find(chooser, "Open Personal Folder", "list item") or find(chooser, "Home", "list item")
        if home is not None:
            activate(home)
    for path in images:
        choose_file(wait_for(lambda: file_row(path), path.name))
    activate(wait_for(lambda: find(chooser, "Open", "button"), "open selected files"))
    wait_for(lambda: len(json.loads(LIBRARY.read_text())["assets"]) == 4, "four imports")
    for path in images:
        path.unlink()
    activate(button("Save"))
    wait_for(
        lambda: all(slot["asset"] for slot in json.loads(LIBRARY.read_text())["collections"][0]["slots"]),
        "four saved assignments",
    )

    background = Gio.Settings.new("org.gnome.desktop.background")
    keys = ("picture-uri", "picture-uri-dark")
    before = [background.get_string(key) for key in keys]
    activate(button("Apply"))
    applied = wait_for(
        lambda: uri if (uri := background.get_string(keys[0])).endswith("/wallpaper.xml") else None,
        "applied wallpaper",
    )
    assert background.get_string(keys[1]) == applied
    assert Path(Gio.File.new_for_uri(applied).get_path()).is_file()
    wait_for(lambda: find(app, "Active", "label"), "active collection")
    window_action("restore")
    wait_for(lambda: [background.get_string(key) for key in keys] == before, "restored wallpaper")
    print("GTK imported all four codecs, applied the collection and restored the desktop", flush=True)

    activate(button("Apply"))
    wait_for(
        lambda: (uri := background.get_string(keys[0])).endswith("/wallpaper.xml") and uri != applied,
        "new slideshow URI",
    )
    button("Apply")  # Wait for the activation to finish before simulating an external write.
    wait_for(lambda: find(app, "Active", "label"), "active collection before external change")
    assert background.set_string(keys[0], before[0])
    Gio.Settings.sync()
    wait_for(lambda: find(app, "Wallpaper changed outside Daylight", "label"), "external change banner")
    window_action("restore")
    activate(button("Restore Unchanged Settings"))
    wait_for(lambda: background.get_string(keys[1]) == before[1], "partial restore")
    explicit = background.get_user_value(keys[0])
    assert explicit is not None and explicit.unpack() == before[0]
    print("GTK detected an external override and did not undo it", flush=True)

    assert background.set_string("picture-options", "none")
    Gio.Settings.sync()
    wait_for(lambda: find(app, "GNOME is set to hide the wallpaper", "label"), "hidden wallpaper")
    activate(button("Apply"))
    activate(button("Apply with Zoom"))
    wait_for(lambda: find(app, "Active", "label"), "active collection with zoom")
    for key, uri in zip(keys, before):
        assert background.set_string(key, uri)
    Gio.Settings.sync()
    wait_for(lambda: find(app, "Wallpaper changed outside Daylight", "label"), "external wallpapers")
    window_action("delete")
    activate(button("Restore & Delete"))
    wait_for(lambda: not collection_names(), "deleted active collection")
    assert background.get_string("picture-options") == "none"
    assert [background.get_user_value(key).unpack() for key in keys] == before
    print("Restore & Delete restored the fit and preserved both external wallpapers", flush=True)


def main():
    Atspi.set_timeout(2000, 4000)
    Atspi.init()
    command = [str(Path(sys.argv[1]).resolve()), *sys.argv[2:]] if len(sys.argv) > 1 else [
        "gtk-launch", "io.github.viniyuji.Daylight",
    ]
    home = Path(os.environ["HOME"])
    Gio.Settings.new("org.gtk.Settings.FileChooser").set_string("startup-mode", "cwd")
    Gio.Settings.sync()
    images = []
    for line in (Path(__file__).resolve().parents[1] / "fixtures/codecs.txt").read_text().splitlines():
        extension, text = line.split()
        path = home / f"daylight-fixture.{extension}"
        path.write_bytes(base64.b64decode(text))
        images.append(path)
    env = dict(os.environ, G_DEBUG="fatal-criticals", GTK_A11Y="atspi")
    with subprocess.Popen(command, env=env, cwd=home) as process:
        try:
            def daylight_app():
                desktop = Atspi.get_desktop(0)
                for i in range(desktop.get_child_count()):
                    entry = desktop.get_child_at_index(i)
                    if entry and (entry.get_name().casefold() == "daylight" or find(entry, "Daylight", "frame")):
                        return entry

            app = wait_for(daylight_app, "Daylight")
            try:
                exercise(app, images)
            except Exception:
                chooser = find(Atspi.get_desktop(0), "Import Images")
                for root in (app, chooser):
                    if root:
                        for node in walk(root):
                            if node.get_name():
                                print(node.get_role_name(), repr(node.get_name()), file=sys.stderr)
                raise
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()


if __name__ == "__main__":
    main()
