# Daylight

Daylight sets scheduled image wallpapers or looping video wallpapers on GNOME. Choose the collection type when you create it. Both work after you close the editor.

![Daylight editing the Tahoe collection](../data/screenshot.png)

## Build

```sh
sudo apt install build-essential
sudo apt-get build-dep .
make deb
```

The package is written to `target/dist/`. For a local run, install Rust 1.92 or newer and:

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev \
  libglib2.0-dev libglib2.0-dev-bin libgdk-pixbuf-2.0-dev gsettings-desktop-schemas
make build
make run
```

## Use

Choose **New Collection**, then:

- **Image Collection**: assign four images, one each for Dawn, Day, Dusk and Night. The default times and fades are ready to use; adjust them if you like. No video or extension is needed.
- **Video Collection**: use **Choose Live Video…** to select one local video. No images, times or fades are needed. Enable **Daylight Live** for motion on GNOME Shell 50 Wayland.

**Save**, then **Apply** to use the selected collection on every monitor. Browsing and saving do not change the wallpaper. **Restore Previous Wallpaper** undoes Daylight’s changes; use it before uninstalling if you want the old wallpaper back.

JPEG, PNG and WebP work on Ubuntu 26.04. Static AVIF works when the system loaders can decode it.

Collections and imported images live in `~/.local/share/daylight`. Keep that directory while a Daylight wallpaper is active. After a time-zone or daylight-saving change, **Realign Schedule** applies only to image schedules.

### Live video (GNOME Shell 50 on Wayland)

Daylight Live loops the same muted video on every monitor. Each desktop fills edge to edge with its own centered crop. In Activities, video previews follow the same rounded corners as image wallpapers. Connecting a display adds it to the current loop; you don’t need to reapply the collection. When playback pauses or the extension is disabled, GNOME shows the still frame extracted on **Apply**.

The video stays in its original location. If a frame cannot be decoded, **Apply** leaves the current wallpaper alone. If the video later moves or becomes unreadable, the extracted frame remains available. Playback stops on lock and suspend. **Play in Power Saver** is on by default; turn it off, save and apply to use the still frame in Power Saver. **Remove Video** clears the reference without deleting the file or changing the collection type.

The DEB installs the companion but does not enable it. If GNOME doesn't list the new extension or still runs the old one after an upgrade, log out and back in. For a source build, run `make install-live-extension` as your normal user before enabling it.

Playback and still-frame extraction use GJS and GStreamer. On Ubuntu 26.04, the DEB recommends `gstreamer1.0-plugins-extra` for VA-API hardware decoding. GStreamer selects a hardware decoder automatically when the GPU and driver support the video format. The recommended `gstreamer1.0-libav` package provides a software fallback for formats such as H.264.

On upgrade, an older collection with both a video and assigned images becomes two collections. The video keeps the original name and the image schedule gets an **(Images)** suffix. The upgrade itself does not change your desktop.

## Development

```sh
make check
make lint
make test
```

`make test-live` checks video playback on landscape and portrait monitors in a disposable GNOME Wayland session, including Activities, looping, display changes, fallback and restoration. A second layout pairs a 1920×1200 panel with an offset 1920×1080 display. It samples the center, bottom and right edges from the same composited frame to catch stale strips that a fresh screenshot could hide.

The test needs GNOME Shell 50, Mutter’s `gdctl`, GJS, GStreamer tools with the base/good plugins, Python GI and a working headless Mutter backend. It generates a short WebM by default. To use your own clip, set `DAYLIGHT_TEST_VIDEO=/absolute/path/to/clip.mp4`; optionally set `DAYLIGHT_TEST_LOOP_SECONDS` to its duration. Neither the source video nor the signed-in desktop is modified.

Design notes are in [ARCHITECTURE.md](ARCHITECTURE.md). To publish a release, bump the version and push a matching `vMAJOR.MINOR.PATCH` tag.
