"""Verify live damage on the real stage-view framebuffer, not a forced repaint."""

import json
import os
from pathlib import Path
import time

from gi.repository import Gio, GLib


root = Path(os.environ["DAYLIGHT_PRIVATE_DCONF_ROOT"])
assert os.environ["DAYLIGHT_OBSERVE_LIVE_EDGES"] == "1"
assert os.environ["DCONF_PROFILE"] == str(root / "dconf-profile")
assert os.environ["XDG_RUNTIME_DIR"] == str(root / "runtime")
assert os.environ["WAYLAND_DISPLAY"] == "daylight-test"
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
# Exercise the render path even when --data-dir selects a historical release
# which the current application's extension-version gate would rightly reject.
ext = "org.gnome.Shell.Extensions"
uuid = GLib.Variant("(s)", ("daylight-live@viniyuji.github.io",))


def extension_call(method):
    return bus.call_sync(ext, "/org/gnome/Shell/Extensions", ext, method, uuid, None,
                         Gio.DBusCallFlags.NONE, 5000, None).unpack()[0]


assert extension_call("EnableExtension"), "Private Shell refused the live wallpaper extension"
info = extension_call("GetExtensionInfo")
print(f'Measuring Daylight Live v{int(info["version"])} from {info["path"]}', flush=True)
bus.call_sync("org.gnome.Shell", "/org/gnome/Shell", "org.freedesktop.DBus.Properties",
              "Set", GLib.Variant("(ssv)", ("org.gnome.Shell", "OverviewActive", GLib.Variant("b", False))),
              None, Gio.DBusCallFlags.NONE, 3000, None)

deadline = time.monotonic() + 15
while True:
    reply = bus.call_sync("org.gnome.Shell", "/io/github/viniyuji/Daylight/Test",
                          "io.github.viniyuji.Daylight.Test", "EdgeFrames", None, None,
                          Gio.DBusCallFlags.NONE, 10000, None)
    screens = json.loads(reply.unpack()[0])
    if screens is not None:
        break
    assert time.monotonic() < deadline, "The renderer never reached the private desktop"
    time.sleep(0.1)

assert {(s["x"], s["y"], s["w"], s["h"], s["primary"]) for s in screens} == {
    (0, 456, 1920, 1200, False), (1920, 0, 1920, 1080, True)}, "Wrong stage-view layout"


def verify(s):
    w, h = s["w"], s["h"]
    tag = f'{w}×{h} at ({s["x"]},{s["y"]})'
    scale = max(w / 1920, h / 1080)
    points = s["points"]
    # Inverse of centered cover. RG identifies a location in the 16:9 video;
    # B identifies its frame phase. An edge stuck on the poster has valid RG.
    expected_rg = [(255 * (0.5 + (x + 0.5 - w / 2) / (1920 * scale)),
                    255 * (0.5 + (y + 0.5 - h / 2) / (1080 * scale))) for x, y in points]
    left = min(range(len(points)), key=lambda i: points[i][0])
    right = max(range(len(points)), key=lambda i: points[i][0])
    expected_span = expected_rg[right][0] - expected_rg[left][0]
    frames = [f["pixels"] for f in s["frames"] if f["ms"] >= 1000]  # Exclude Shell's startup fades.
    assert len(frames) >= 4, f"{tag}: only {len(frames)} natural paints in the observation window"
    phases = []
    for frame in frames:
        center = frame[0][2]
        phase = min((32, 224), key=lambda b: abs(b - center))
        assert abs(center - phase) <= 24, f"{tag}: expected blinking video at the center, got {frame[0]}"
        phases.append(phase)
    changes = sum(a != b for a, b in zip(phases, phases[1:]))
    assert changes >= 3, f"{tag}: only {changes} center phase changes in {len(frames)} natural paints"
    # Print one simultaneous center/right/bottom/corner quartet from each
    # phase. A regression then records which strips froze, even on a headless run.
    outer = [i for i, (x, y) in enumerate(points) if i == 0 or x == w - 1 or y == h - 1]
    evidence = [[frames[phases.index(phase)][i][2] for i in outer] for phase in (32, 224)]
    print(f"{tag}: {len(frames)} natural paints, {changes} center phase changes; B at "
          f"center/right/bottom/corner, low={evidence[0]}, high={evidence[1]}", flush=True)
    for frame, phase in zip(frames, phases, strict=True):
        for point, (r, g, b), (er, eg) in zip(points, frame, expected_rg, strict=True):
            assert abs(b - phase) <= 24, (
                f"{tag}: stale pixel at {point} in the same frame as center B={phase}; got B={b}. "
                f"Simultaneous blue samples (center, left, right strip, bottom strip, corner): "
                f"{[p[2] for p in frame]}")
            assert max(abs(r - er), abs(g - eg)) <= 12, (
                f"{tag}: discontinuous or miscropped frame at {point}: "
                f"expected RG {(round(er), round(eg))}, got {(r, g)}")
        # A stretched 16:9 frame has nearly the right color at each edge but
        # spans the whole red ramp, instead of cropping ~5% from each side.
        span = frame[right][0] - frame[left][0]
        assert abs(span - expected_span) <= 12, (
            f"{tag}: wrong width of the visible source crop (red span {span})")


for screen in sorted(screens, key=lambda s: not s["primary"]):
    verify(screen)
