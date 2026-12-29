"""Observe live wallpaper on the private Shell's real, headless Wayland stage."""

import json
import os
from pathlib import Path
import subprocess
import sys
import time

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf, Gio, GLib


root = Path(os.environ["DAYLIGHT_PRIVATE_DCONF_ROOT"])
assert os.environ["DCONF_PROFILE"] == str(root / "dconf-profile")
assert os.environ["XDG_RUNTIME_DIR"] == str(root / "runtime")
assert os.environ["WAYLAND_DISPLAY"] == "daylight-test"
assert os.environ["DAYLIGHT_OBSERVE_LIVE"] == "1"
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
background = Gio.Settings.new("org.gnome.desktop.background")
generated = "DAYLIGHT_TEST_VIDEO" not in os.environ


def overview(active):
    deadline = time.monotonic() + 10
    while True:
        try:
            bus.call_sync("org.gnome.Shell", "/org/gnome/Shell", "org.freedesktop.DBus.Properties",
                          "Set", GLib.Variant("(ssv)", ("org.gnome.Shell", "OverviewActive",
                                                       GLib.Variant("b", active))),
                          None, Gio.DBusCallFlags.NONE, 3000, None)
            return
        except GLib.Error as error:
            if not error.matches(Gio.dbus_error_quark(), Gio.DBusError.UNKNOWN_METHOD) or time.monotonic() > deadline:
                raise
            time.sleep(0.1)


def sample():
    reply = bus.call_sync("org.gnome.Shell", "/io/github/viniyuji/Daylight/Test",
                          "io.github.viniyuji.Daylight.Test", "Sample", None, None,
                          Gio.DBusCallFlags.NONE, 5000, None)
    state = json.loads(reply.unpack()[0])
    assert not state["inSwitcher"], f"Player appeared in the task switcher: {state}"
    assert not state["focused"], f"Player took keyboard focus: {state}"
    assert not state["picked"], f"Player intercepted pointer input: {state}"
    assert all(p["skipTaskbar"] for p in state["players"]), f"Player listed in taskbar: {state}"
    return state


def set_profile(profile):
    assert os.environ["DBUS_SYSTEM_BUS_ADDRESS"] == os.environ["DBUS_SESSION_BUS_ADDRESS"]
    iface = "org.freedesktop.UPower.PowerProfiles"
    bus.call_sync(iface, "/org/freedesktop/UPower/PowerProfiles", "org.freedesktop.DBus.Properties",
                  "Set", GLib.Variant("(ssv)", (iface, "ActiveProfile", GLib.Variant("s", profile))),
                  None, Gio.DBusCallFlags.NONE, 3000, None)


def lock_mode(locked):
    bus.call_sync("org.gnome.Shell", "/io/github/viniyuji/Daylight/Test",
                  "io.github.viniyuji.Daylight.Test", "SetLockMode", GLib.Variant("(b)", (locked,)),
                  None, Gio.DBusCallFlags.NONE, 3000, None)


def pixels(state):
    return {name: m["pixels"] for name, m in state["monitors"].items()}


def check_coordinate_pixels(state):
    # Our square test video encodes source X in red and Y in green. This
    # measures the actual crop, independently of the compositor actor boxes.
    for name, m in state["monitors"].items():
        w, h = m["width"], m["height"]
        for (u, v), (r, g, _) in zip(state["points"], m["pixels"], strict=True):
            er = 255 * (0.5 + (u - 0.5) * w / max(w, h))
            eg = 255 * (0.5 + (v - 0.5) * h / max(w, h))
            assert max(abs(r - er), abs(g - eg)) <= 12, (
                f"{name}: wrong video crop at {(u, v)}: expected RG {(round(er), round(eg))}, got {(r, g)}")


def check_native_poster(state):
    # Compare against the actual extracted JPEG, not the live decoder's color
    # conversion. The private desktop is explicitly configured to use Zoom.
    path = Gio.File.new_for_uri(background.get_string("picture-uri")).get_path()
    poster = GdkPixbuf.Pixbuf.new_from_file(path)
    sample_pixel = GdkPixbuf.Pixbuf.new(GdkPixbuf.Colorspace.RGB, False, 8, 1, 1)
    for name, m in state["monitors"].items():
        w, h = m["width"], m["height"]
        scale = max(w / poster.get_width(), h / poster.get_height())
        left, top = (w - poster.get_width() * scale) / 2, (h - poster.get_height() * scale) / 2
        for (u, v), rgb in zip(state["points"], m["pixels"], strict=True):
            poster.scale(sample_pixel, 0, 0, 1, 1, left - int(w * u), top - int(h * v),
                         scale, scale, GdkPixbuf.InterpType.BILINEAR)
            expected = list(sample_pixel.get_pixels()[:3])
            assert max(abs(a - b) for a, b in zip(expected, rgb)) <= 16, (
                f"{name}: wrong native poster at {(u, v)}: expected {expected}, got {rgb}")


def check_mirrors(state, aspect):
    monitors, layers = state["monitors"], state["layers"]
    assert len(state["players"]) == 1, "Expected exactly one renderer window"
    sw, sh = state["players"][0]["size"]
    assert sw and sh and abs(sw - sh * aspect) <= max(2, 2 * aspect), (
        f"Source {sw}×{sh} does not match the video's display aspect {aspect:g}")
    assert state["copies"] and all(n == 1 for n in state["copies"]), "Expected one mirror per Shell background"
    allocated = set()
    for layer in layers:
        assert layer["monitor"] >= 0 and layer["sameSource"] and not layer["reactive"], "Wrong source, parent or input"
        if not layer["view"]:  # Unmapped workspaces need not have an allocation.
            continue
        x, y, w, h = layer["view"]
        if w < 1 or h < 1:
            continue
        scale = max(w / sw, h / sh)
        expected = [x + (w - sw * scale) / 2, y + (h - sh * scale) / 2, sw * scale, sh * scale]
        assert all(abs(a - b) <= 2 for a, b in zip(layer["frame"], expected)), f"Not centered cover: {layer}"
        # A screenshot can repaint the entire scene even when ordinary video
        # damage misses part of this view. Check Clutter's actual repaint bounds too.
        assert layer["paintBox"], f"No paint volume for visible mirror: {layer}"
        left, top, right, bottom = layer["paintBox"]
        assert left <= x + 1 and top <= y + 1 and right >= x + w - 1 and bottom >= y + h - 1, (
            f"Video repaint misses a background edge: {layer}")
        allocated.add(layer["monitor"])
    assert allocated == {m["index"] for m in monitors.values()}, "Missing a painted monitor background"

    if generated and not state["overview"]:
        check_coordinate_pixels(state)


def has_motion(sequence):
    pairs = list(zip(sequence, sequence[1:]))
    if generated:
        # A fade (or a static poster) cannot produce both phases of the blue
        # blink repeatedly at the same fixed position after Activities settles.
        for i in range(len(sequence[0])):
            changes = [b[i][2] - a[i][2] for a, b in pairs]
            if max(changes) >= 48 and min(changes) <= -48:
                return True
        return False
    # A supplied movie has no prescribed pattern. Demand several distinct
    # changes in composited content, not a cursor, clock or one transition.
    return sum(any(abs(c - d) >= 3 for p, q in zip(a, b) for c, d in zip(p, q)) for a, b in pairs) >= 3


def observe(playing, *, in_overview=False, locked=False, outputs=None, player=None, reference=None):
    aspect = None
    if playing:
        poster = Gio.File.new_for_uri(background.get_string("picture-uri")).get_path()
        _, w, h = GdkPixbuf.Pixbuf.get_file_info(poster)
        aspect = w / h  # The extracted, oriented poster has display (square) pixels.
    deadline = time.monotonic() + 18
    ready_since = first_at = last = reason = None
    frames = []
    while time.monotonic() < deadline:
        time.sleep(0.11)
        try:
            last = sample()
        except GLib.Error as error:  # The probe or monitors may still be starting.
            ready_since = first_at = None
            frames.clear()
            reason = str(error)
            continue
        try:
            monitors = last["monitors"]
            assert last["overview"] == in_overview and last["locked"] == locked and not last["animating"], "Shell mode"
            if outputs is None:
                orientations = {m["width"] > m["height"] for m in monitors.values()}
                assert len(monitors) == 2 and orientations == {True, False}, "Expected landscape + portrait"
            else:
                assert set(monitors) == set(outputs), "Monitor topology"
            if playing:
                check_mirrors(last, aspect)
                if player:
                    assert identity(last) == player, "Renderer replaced during monitor/Shell change"
            else:
                assert not last["players"] and not last["layers"], "Live renderer or mirror remained"
            if reference is not None:
                assert pixels(last) == reference, "Native wallpaper pixels not restored on every monitor"
        except AssertionError as error:
            ready_since = first_at = None
            frames.clear()
            reason = str(error)
            continue
        now = time.monotonic()
        if ready_since is None:
            ready_since = now
        if now - ready_since < 1:
            continue
        if locked:
            return last  # Shell's lock UI itself may animate.
        frame = pixels(last)
        if not frames or (not playing and frames[-1] != frame):
            first_at = now
            frames.clear()
        frames.append(frame)
        if now - first_at >= 0.7 and (not playing or all(
                has_motion([f[name] for f in frames]) for name in monitors)):
            return last
        reason = "Waiting for per-monitor motion" if playing else "Waiting for stable native pixels"
    info = bus.call_sync("org.gnome.Shell.Extensions", "/org/gnome/Shell/Extensions",
                         "org.gnome.Shell.Extensions", "GetExtensionInfo",
                         GLib.Variant("(s)", ("daylight-live@viniyuji.github.io",)), None,
                         Gio.DBusCallFlags.NONE, 3000, None).unpack()[0]
    raise AssertionError(f"Expected motion={playing}, overview={in_overview}, outputs={outputs}: {reason}; "
                         f"last sample: {last}; extension state={info.get('state')} error={info.get('error')}")


def identity(state):
    player, = state["players"]
    return player["id"], player["pid"]


def check_workspace_corners():
    bus.call_sync("org.gnome.Shell", "/io/github/viniyuji/Daylight/Test",
                  "io.github.viniyuji.Daylight.Test", "CheckWorkspaceCorners", None, GLib.VariantType.new("()"),
                  Gio.DBusCallFlags.NONE, 10000, None)
    print("Activities: video matches the native card inside and outside all four corners", flush=True)


def change_topology(desktop):
    # The probe only hands out connectors belonging to separate virtual outputs
    # on this private Shell. gdctl applies temporarily; never use --persistent.
    primary, = [name for name, m in desktop["monitors"].items() if m["primary"]]
    other, = set(desktop["monitors"]) - {primary}
    player = identity(desktop)
    subprocess.run(["gdctl", "set", "-L", "-M", other, "--primary"], check=True, timeout=10)
    try:
        observe(True, outputs={other}, player=player)
    finally:
        subprocess.run(["gdctl", "set", "-L", "-M", primary, "--primary",
                        "-L", "-M", other, "--right-of", primary], check=True, timeout=10)
    again = observe(True, outputs={primary, other}, player=player)
    assert again["monitors"][primary]["primary"]
    print(f"Disabled and re-enabled {primary}; {other} retained player {player}, both outputs moving", flush=True)


overview(False)
baseline = root / "fallback-pixels.json"
original = root / "original-pixels.json"
mode = sys.argv[1]
if mode in ("original", "baseline"):
    state = observe(False)
    if mode == "baseline":
        check_native_poster(state)
    if mode == "original":
        rgb = GdkPixbuf.Pixbuf.new_from_file(str(root / "previous.png")).get_pixels()[:3]
        assert all(max(abs(a - b) for a, b in zip(p, rgb)) <= 4
                   for screen in pixels(state).values() for p in screen), "Original solid image not visible"
    (original if mode == "original" else baseline).write_text(json.dumps(pixels(state)))
elif mode in ("images", "restored"):
    assert background.get_string("picture-uri").endswith("/wallpaper.xml" if mode == "images" else "/previous.png")
    observe(False, reference=json.loads(original.read_text()))
    print(f"{mode}: no live windows or mirrors; native image visible on every output", flush=True)
elif mode == "motion":
    observe(True)
elif mode == "conserve":
    applied = background.get_string("picture-uri")
    fallback = json.loads(baseline.read_text())
    observe(False, reference=fallback)
    set_profile("balanced")
    try:
        observe(True)
    finally:
        set_profile("power-saver")
    observe(False, reference=fallback)
    assert background.get_string("picture-uri") == applied
    set_profile("balanced")
    observe(True)  # Test Restore from a playing wallpaper, not an already paused one.
    print("Power Saver revealed the poster on both monitors; Balanced resumed both", flush=True)
elif mode == "playing":
    source = Path(sys.argv[2])
    assert source.parent == root  # Never rename the user's original video.
    desktop = observe(True)
    player = identity(desktop)
    start = time.monotonic()
    overview(True)
    observe(True, in_overview=True, player=player)
    check_workspace_corners()
    overview(False)

    # For the short generated fixture (or a supplied clip of known duration),
    # ensure new frames are still reaching the compositor *after* its end.
    time.sleep(max(0, float(sys.argv[3]) + 0.6 - (time.monotonic() - start)))
    observe(True, player=player)
    after_end = " (including after EOS)" if float(sys.argv[3]) > 0 else ""
    print(f"Centered cover and moving desktop/Activities pixels on both monitors{after_end}, player {player}", flush=True)
    change_topology(desktop)

    applied = background.get_string("picture-uri")
    assert applied == background.get_string("picture-uri-dark") and applied.endswith("/poster.jpg")
    moved = source.with_suffix(".moved")
    source.rename(moved)
    try:
        observe(False, reference=json.loads(baseline.read_text()))
        assert background.get_string("picture-uri") == applied
    finally:
        moved.rename(source)
    observe(True)
    # An external change to even the currently unused theme must win.
    dark = Gio.Settings.new("org.gnome.desktop.interface").get_string("color-scheme") == "prefer-dark"
    active, inactive = ("picture-uri-dark", "picture-uri") if dark else ("picture-uri", "picture-uri-dark")
    previous_uri = (root / "previous.png").as_uri()
    assert background.set_string(inactive, previous_uri)
    Gio.Settings.sync()
    observe(False, reference=json.loads(baseline.read_text()))
    assert background.set_string(active, previous_uri)
    Gio.Settings.sync()
    observe(False, reference=json.loads(original.read_text()))
    for key in (active, inactive):
        assert background.set_string(key, applied)
    Gio.Settings.sync()
    observe(True)
    print("Missing file and external URI revealed the underlying wallpaper", flush=True)

    lock_mode(True)
    try:
        observe(False, locked=True)
    finally:
        lock_mode(False)
    observe(True)
    print("Unlock-dialog mode stopped playback; returning to the desktop resumed it", flush=True)
else:
    raise AssertionError(f"Unknown test mode {mode}")
