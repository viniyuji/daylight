# Daylight

Daylight is a GNOME app for wallpapers that follow the time of day. A collection has one image each for Dawn, Day, Dusk and Night. GNOME keeps playing the schedule after you close the app.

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

1. Create a collection and import images for the four periods.
2. Set each start time (`HH:MM`) and, if you want, a crossfade.
3. **Save**, then **Apply**. Saving does not change the wallpaper already playing.
4. **Restore Previous Wallpaper** undoes Daylight's changes. Do that before uninstalling if you want the old wallpaper back.

JPEG, PNG and WebP work on Ubuntu 26.04. Static AVIF works when the system loaders can decode it.

Collections and images live in `~/.local/share/daylight`. Keep that directory while a Daylight wallpaper is active. After a time-zone or daylight-saving change, use **Realign Schedule**.

## Development

```sh
make check
make lint
make test
```

Design notes are in [ARCHITECTURE.md](ARCHITECTURE.md). To publish a release, bump the version and push a matching `vMAJOR.MINOR.PATCH` tag.
