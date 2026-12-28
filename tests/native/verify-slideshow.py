"""Verify an actual Daylight file using the GNOME Shell's native parser."""

import sys
import xml.etree.ElementTree as ET
from pathlib import Path

import gi

gi.require_version("GnomeBG", "4.0")
from gi.repository import GnomeBG


path, fade = Path(sys.argv[1]), int(sys.argv[2])
tree = ET.parse(path).getroot()
static = tree.findall("static")
transitions = tree.findall("transition")
show = GnomeBG.BGSlideShow.new(str(path))
assert show.load()
assert show.get_total_duration() == 86_400
assert show.get_num_slides() == len(static) + len(transitions)
assert len(transitions) == (4 if fade else 0)
for i, frame in enumerate(static):
    ok, _, duration, fixed, file1, _ = show.get_slide(i, 1920, 1080)
    assert ok and fixed and duration == int(frame.findtext("duration"))
    assert file1 == frame.findtext("file") and Path(file1).is_file()
if transitions:
    assert transitions[-1].findtext("to") == static[0].findtext("file")
print(f"GnomeBG accepted {show.get_num_slides()} segments over 24 h; {len(transitions)} fades")
