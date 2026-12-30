# Daylight

Daylight sets scheduled image wallpapers or looping video wallpapers on GNOME. Choose the collection type when you create it. Both work after you close the editor.

## Screenshots

| Collection | In Daylight | On the desktop |
| --- | --- | --- |
| Image · Ridgeline | ![Ridgeline image schedule](../data/app-ridgeline.webp) | ![Ridgeline daytime wallpaper](../data/desktop-ridgeline.webp) |
| Video · [Northern Lights](../data/northern-lights.webm) | ![Northern Lights video settings](../data/app-video.webp) | ![Aurora moving over the mountains during playback](../data/desktop-video.gif) |

## Build

```sh
sudo apt install build-essential
sudo apt-get build-dep .
make deb
```

## Use

Choose **New Collection**, then pick a wallpaper type:

- **Image Collection:** Assign one image each to Dawn, Day, Dusk and Night. Use the default schedule or adjust the times and fades.
- **Video Collection:** Select a local clip with **Choose Live Video…**. Then, in GNOME extensions, enable the **Daylight Live Wallpaper** extension. Without the extension, GNOME shows a still frame. Keep the video in its original location.

Choose **Save**, then **Apply** to set the wallpaper on every monitor. You can now close Daylight. To undo the change, choose **Restore Previous Wallpaper**.

The DEB includes Daylight Live. If you built from source, run `make install-live-extension` before enabling it.

## Development

```sh
make check
make lint
make test
```

`make test-live` checks video playback on landscape and portrait monitors in a disposable GNOME Wayland session, including Activities, looping, display changes, fallback and restoration. A second layout pairs a 1920×1200 panel with an offset 1920×1080 display. It samples the center, bottom and right edges from the same composited frame to catch stale strips that a fresh screenshot could hide.

The test needs GNOME Shell 50, Mutter’s `gdctl`, GJS, GStreamer tools with the base/good plugins, Python GI and a working headless Mutter backend. It generates a short WebM by default. To use your own clip, set `DAYLIGHT_TEST_VIDEO=/absolute/path/to/clip.mp4`; optionally set `DAYLIGHT_TEST_LOOP_SECONDS` to its duration. Neither the source video nor the signed-in desktop is modified.

Design notes are in [ARCHITECTURE.md](ARCHITECTURE.md). To publish a release, bump the version and push a matching `vMAJOR.MINOR.PATCH` tag.
