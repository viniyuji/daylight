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


def wait_for(predicate, description, timeout=8):
    deadline = time.monotonic() + timeout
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


def select_item(node):
    while parent := node.get_parent():
        selection = parent.get_selection_iface()
        if selection and selection.select_child(node.get_index_in_parent()):
            return
        node = parent
    raise AssertionError("GTK did not expose a selectable row")


def library():
    return json.loads(LIBRARY.read_text())


def collection_names():
    return [c["name"] for c in library()["collections"]]


def collection(kind):
    return next((c for c in library()["collections"] if c["kind"] == kind), None)


def exercise(app, images, video):
    def button(name):
        return wait_for(
            lambda: node if enabled(node := find(app, name, "button")) else None, name,
        )

    def disabled(name):
        button("New collection")  # Do not mistake a busy window for a disabled action.
        node = wait_for(lambda: find(app, name, "button"), name)
        assert not enabled(node), f"{name} unexpectedly enabled"

    def choose_kind(open_chooser, response):
        open_chooser()
        button("Image Collection")
        button("Video Collection")
        activate(button(response))
        wait_for(lambda: not find(app, "Video Collection", "button"), "type chooser closed")

    def check_editor(kind):
        image_controls = {"Import Images…", "Dawn start time", "Day start time",
                          "Dusk start time", "Night start time", "Now", "Preview time of day",
                          "Crossfade", "Fade duration in seconds"}
        video_controls = {"Choose Live Video…", "Play in Power Saver", "GNOME Shell extension"}
        required, hidden = (
            (image_controls, video_controls | {"Remove Video", "Enable Extension"})
            if kind == "images" else (video_controls, image_controls | {"Daily Schedule", "Transitions"})
        )
        button("Import Images…" if kind == "images" else "Choose Live Video…")
        labels = {text for node in walk(app) for text in (node.get_name(), node.get_description())}
        assert required <= labels, f"Missing {kind} controls: {required - labels}"
        assert not hidden & labels, f"Unexpected {kind} controls: {hidden & labels}"

    bus = Gio.bus_get_sync(Gio.BusType.SESSION)

    def window_action(name):
        # GTK exports the same actions used by the menu, without needing a
        # Wayland pointer serial to show the menu popup in a headless session.
        target = ("io.github.viniyuji.Daylight", "/io/github/viniyuji/Daylight/window/1",
                  "org.gtk.Actions")
        wait_for(lambda: bus.call_sync(
            *target, "Describe", GLib.Variant("(s)", (name,)), None,
            Gio.DBusCallFlags.NONE, 3000, None,
        ).unpack()[0][0], f"enabled {name} action")
        bus.call_sync(
            *target, "Activate", GLib.Variant("(sava{sv})", (name, [], {})),
            None, Gio.DBusCallFlags.NONE, 3000, None,
        )

    def edit(name, value):
        field = wait_for(lambda: find(app, name, "text"), name)
        assert field.get_editable_text_iface().set_text_contents(value)

    def pick(label, title, paths):
        activate(button(label))
        # GNOME may host the chooser in a separate process via the portal.
        chooser = wait_for(lambda: find(Atspi.get_desktop(0), title), "file chooser")

        def file_row(path):
            return find(chooser, f"{path.name}. File", "table cell") or find(chooser, path.name)

        if not file_row(paths[0]):
            home = find(chooser, "Open Personal Folder", "list item") or find(chooser, "Home", "list item")
            if home is not None:
                activate(home)
        for path in paths:
            select_item(wait_for(lambda: file_row(path), path.name))
        activate(wait_for(lambda: find(chooser, "Open", "button"), "open selected files"))

    background = Gio.Settings.new("org.gnome.desktop.background")
    keys = ("picture-uri", "picture-uri-dark")
    before = [background.get_string(key) for key in keys]

    def apply(kind):
        activate(button("Apply"))
        uri = wait_for(
            lambda: uri if (uri := background.get_string(keys[0])) != before[0] else None,
            f"applied {kind} wallpaper", timeout=20,
        )
        assert background.get_string(keys[1]) == uri
        path = Path(Gio.File.new_for_uri(uri).get_path())
        assert path.is_file()
        if kind == "images":
            assert path.name == "wallpaper.xml"
        manifest = json.loads(path.with_name("manifest.json").read_text())
        assert manifest["kind"] == kind and manifest["collection"] == collection(kind)["id"]
        return uri, manifest

    def empty_new():
        activate(button("New Collection"))

    def sidebar_new():
        activate(button("New collection"))

    choice_before = LIBRARY.read_bytes() if LIBRARY.exists() else None
    choose_kind(empty_new, "Cancel")
    assert (LIBRARY.read_bytes() if LIBRARY.exists() else None) == choice_before
    choose_kind(empty_new, "Image Collection")
    wait_for(lambda: collection("images"), "new image collection")
    check_editor("images")
    disabled("Apply")
    edit("Name", "GTK Smoke Test")
    edit("Description", "Saved through GTK")
    unsaved = LIBRARY.read_bytes()
    choose_kind(sidebar_new, "Cancel")
    # Ctrl+N activates win.new too. Choosing a type still must not discard edits
    # or insert a collection until the user confirms that separate decision.
    choose_kind(lambda: window_action("new"), "Video Collection")
    button("Discard Changes")
    activate(button("Cancel"))
    button("Save")
    assert LIBRARY.read_bytes() == unsaved
    activate(button("Save"))
    wait_for(lambda: collection_names() == ["GTK Smoke Test"], "saved incomplete image draft")
    assert library()["schema_version"] == 2
    image = collection("images")
    assert image["description"] == "Saved through GTK" and not any(s["asset"] for s in image["slots"])
    assert "live_video" not in image and "play_in_power_saver" not in image
    disabled("Apply")

    window_action("duplicate")
    wait_for(
        lambda: collection_names() == ["GTK Smoke Test", "Copy of GTK Smoke Test"],
        "duplicated image collection",
    )
    window_action("delete")
    activate(button("Delete Collection"))
    wait_for(lambda: collection_names() == ["GTK Smoke Test"], "deleted duplicate")

    # This invalid entry remains in the hidden image editor after discarding.
    # It must neither dirty the new video collection nor prevent saving it.
    edit("Dawn start time", "bad")
    choose_kind(sidebar_new, "Video Collection")
    activate(button("Discard Changes"))
    wait_for(lambda: collection("video"), "separate video collection")
    check_editor("video")
    disabled("Apply")
    disabled("Save")
    edit("Name", "GTK Video Test")
    activate(button("Save"))
    wait_for(lambda: collection_names() == ["GTK Smoke Test", "GTK Video Test"], "saved empty video draft")
    video_draft = collection("video")
    assert video_draft.get("live_video") is None
    assert "slots" not in video_draft and "fade_seconds" not in video_draft
    disabled("Apply")
    pick("Choose Live Video…", "Choose Live Video", [video])
    wait_for(lambda: find(app, video.name, "label"), "selected video")
    assert collection("video").get("live_video") is None
    power = wait_for(lambda: find(app, "Play in Power Saver", "switch"), "power preference")
    assert power.get_state_set().contains(Atspi.StateType.CHECKED)
    activate(power)
    disabled("Apply")  # A complete but unsaved draft cannot be applied.
    activate(button("Save"))
    wait_for(lambda: (path := collection("video").get("live_video")) and Path(path).samefile(video),
             "saved video reference")
    assert collection("video")["play_in_power_saver"] is False
    assert [background.get_string(key) for key in keys] == before
    assert not library()["assets"]  # Video must apply without any imported stills.
    # Opening even a complete, saved collection is just browsing. Apply is the
    # only action that should change the wallpaper on the connected monitors.
    for name, kind in [("GTK Smoke Test", "images"), ("GTK Video Test", "video")]:
        select_item(wait_for(lambda: find(app, name, "label"), name))
        check_editor(kind)
        assert [background.get_string(key) for key in keys] == before
    if not video.is_symlink():  # Only move the fixture this test generated.
        offline = video.with_suffix(".offline")
        video.rename(offline)
        try:
            window_action("reload")
            wait_for(lambda: find(app, "Video file unavailable: The file is missing.", "label"),
                     "missing video reported")
            disabled("Apply")
        finally:
            offline.rename(video)
        window_action("reload")
    video_uri, manifest = apply("video")
    assert manifest["live_video"] == collection("video")["live_video"]
    assert manifest["play_in_power_saver"] is False
    wait_for(lambda: find(app, "Applied", "label"), "applied video collection")
    if os.environ.get("DAYLIGHT_OBSERVE_LIVE") == "1":
        activate(button("Enable Extension"))
        wait_for(lambda: find(app, "Enabled", "label"), "explicitly enabled Daylight Live")
    activate(button("Remove Video"))
    activate(button("Save"))
    wait_for(lambda: collection("video").get("live_video") is None, "removed video")
    check_editor("video")
    disabled("Apply")
    assert video.is_file() and background.get_string(keys[0]) == video_uri
    wait_for(lambda: find(app, "Applied · older revision", "label"), "saved draft differs from applied video")
    window_action("restore")
    wait_for(lambda: [background.get_string(key) for key in keys] == before, "restored video wallpaper")
    wait_for(lambda: not find(app, "Applied · older revision", "label"), "cleared video activation")
    window_action("delete")
    activate(button("Delete Collection"))
    wait_for(lambda: collection_names() == ["GTK Smoke Test"], "deleted video collection")
    check_editor("images")
    print("GTK applied a single video, removed it without deleting the source, and restored the desktop", flush=True)

    pick("Import Images…", "Import Images", images)
    wait_for(lambda: len(library()["assets"]) == 4, "four imports")
    for path in images:
        path.unlink()
    activate(button("Save"))
    wait_for(
        lambda: all(slot["asset"] for slot in collection("images")["slots"]),
        "four saved assignments",
    )
    applied, manifest = apply("images")
    assert manifest.get("live_video") is None
    wait_for(lambda: find(app, "Active", "label"), "active image collection")
    window_action("restore")
    wait_for(lambda: [background.get_string(key) for key in keys] == before, "restored image wallpaper")
    print("GTK saved an incomplete image draft, imported four codecs, applied and restored it", flush=True)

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
    if source := os.environ.get("DAYLIGHT_TEST_VIDEO"):
        video = home / "daylight-motion.mp4"
        video.symlink_to(Path(source).resolve(strict=True))
    else:
        video = home / "daylight-motion.webm"
        subprocess.run(["gst-launch-1.0", "-q", "videotestsrc", "num-buffers=12", "!",
                        "vp8enc", "!", "webmmux", "!", "filesink", f"location={video}"], check=True)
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
                exercise(app, images, video)
            except Exception:
                desktop = Atspi.get_desktop(0)
                chooser = find(desktop, "Import Images") or find(desktop, "Choose Live Video")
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
