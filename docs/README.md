# Daylight

Daylight is a native GNOME app for building wallpapers that follow the time of day. A collection contains one image each for Dawn, Day, Dusk and Night, with a start time per period and an optional crossfade. GNOME plays the schedule; Daylight does not need to stay open.

## Install on Ubuntu

The reference distribution is Ubuntu 26.04 LTS (`amd64`) with a GNOME session. Download the DEB from [GitHub Releases](https://github.com/viniyuji/daylight/releases) or build it locally. From the directory containing the DEB:

```sh
sudo apt install ./daylight_0.1.1_amd64.deb
```

Open **Daylight** from the GNOME app grid, or run `daylight` in your session as your normal user.

### Build the DEB

From the repository root, install the tooling and let APT read the build dependencies from [debian/control](../debian/control):

```sh
sudo apt install build-essential
sudo apt-get build-dep .
make deb
```

Debian's packaging tools check the installed Ubuntu packages, so a Rust toolchain from `rustup` alone does not satisfy `cargo` and `rustc` in `Build-Depends`. This does not affect `make build`. To check the packaging prerequisites without starting a build, run `make check-deb-deps`.

`make deb` vendors the locked Cargo dependencies, builds the DEB offline in a temporary source tree, and saves it to `target/dist/`. Only vendoring may need network access. See [debian/README.source](../debian/README.source) for the manual and fully offline build steps.

### Build locally

Install Rust 1.92 or newer and the Ubuntu development packages:

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev \
  libglib2.0-dev libglib2.0-dev-bin libgdk-pixbuf-2.0-dev gsettings-desktop-schemas
make build     # or cargo build --locked
make run       # or cargo run --locked
```

GNOME installs the runtime libraries, but building also requires the `-dev` packages. If `pkg-config` cannot find `gtk4.pc` or `graphene-gobject-1.0.pc`, install `libgtk-4-dev` and `libadwaita-1-dev`; APT pulls in `libgraphene-1.0-dev` automatically. Run `make check-deps` to verify the desktop build prerequisites without starting Cargo. Standard Ubuntu installations do not need a custom `PKG_CONFIG_PATH`.

Run all repository commands from the project root. The app uses GTK 4.10+ and libadwaita 1.5+. Those are API floors, not a guarantee of GNOME or codec compatibility on every system with those libraries.

## Use

1. Select **New Collection**, enter a name and optional description, and use **Import Images**. Multiple images fill empty periods; additional images remain available under **Use Imported Image**. Each period's menu also lets you replace, remove or swap its image.
2. Set the period start times in `HH:MM` (24-hour clock). When a fade is enabled, it finishes at the next period's start. Disable **Crossfade** for a direct switch. Use the preview slider to inspect any time of day.
3. **Save** records the collection. **Apply** publishes that saved revision to GNOME for both light and dark appearance. Editing or saving does not change a revision already playing. The collection menu offers **Duplicate Collection** and **Delete Collection**.
4. Choose **Restore Previous Wallpaper** in the collection menu to undo Daylight's changes. If a setting was changed outside Daylight, you can restore only the settings still managed by Daylight. If the previous image is no longer readable, select another wallpaper in GNOME. Before removing the app and its personal data, restore or choose another wallpaper.

JPEG, PNG and WebP are supported on the reference system, as is static AVIF through Ubuntu's Glycin loaders. On other systems AVIF requires a working decoder in both GdkPixbuf and GNOME. An import keeps a managed copy of the original and a PNG thumbnail. Files are identified by their contents; imports are limited to 64 MiB per file, 16,384 pixels per side and 80 megapixels. The schedule does not play animations embedded in image files.

## Storage and compatibility

- Collections, originals and generated XML: `$XDG_DATA_HOME/daylight` (default `~/.local/share/daylight`).
- Activation and restore state: `$XDG_STATE_HOME/daylight` (default `~/.local/state/daylight`).
- Regenerable thumbnails: `$XDG_CACHE_HOME/daylight` (default `~/.cache/daylight`).

Keep the managed data directory while using a Daylight wallpaper; GNOME reads the XML and images from it. Removing the DEB does not change wallpaper preferences or erase these files. Published revisions and originals are retained, including files no longer referenced by the library.

The schedule uses manually entered local times and repeats every 86,400 seconds. After a time-zone or daylight-saving offset change, use **Realign Schedule** to keep the wallpaper that is already playing aligned with local time. Any edits you saved after applying it stay unapplied; choose **Apply** to publish them. GNOME samples the schedule, so rendering need not switch on the exact second. In a session without writable GNOME wallpaper settings, the collection editor can still be used. Flatpak, Snap and other desktop environments are outside the current compatibility target.

## Tests and design

```sh
make check
make lint
make test-core
DAYLIGHT_REQUIRE_AVIF=1 DAYLIGHT_GNOME_PARSER=1 make test
```

`make check` checks all Rust targets without linking them. `make lint` runs the formatting check and Clippy; use `make fmt` to apply formatting. The last test command targets Ubuntu with the native loaders, `python3-gi` and `gir1.2-gnomebg-4.0` installed. It exercises the real image importer, the GNOME XML parser and GSettings with an in-memory backend. To test real dconf without changing your desktop:

```sh
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="/usr/bin/python3 tests/native/session.py --" \
  cargo test --locked --test native dconf_private_session -- --ignored --nocapture
```

For GNOME Shell 50, the harness can also observe the actual Mutter calls across an imminent phase boundary, with the Daylight editor closed. The observer is a test extension enabled only in the temporary session; it is not part of the DEB.

```sh
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="/usr/bin/python3 tests/native/session.py --observe-playback --" \
  cargo test --locked --test native mutter_plays_daily_switch_with_and_without_fade \
  -- --ignored --nocapture
```

The same harness can run the GTK smoke test using `gir1.2-atspi-2.0`. Build the app first and launch it in the private session with `/usr/bin/python3 tests/native/session.py -- /usr/bin/python3 tests/native/gtk-smoke.py target/debug/daylight`. To exercise the DEB's actual desktop entry without installing it on the host:

```sh
dpkg-deb --extract target/dist/daylight_0.1.1_amd64.deb target/installed
/usr/bin/python3 tests/native/session.py --data-dir target/installed/usr/share -- \
  env "PATH=$PWD/target/installed/usr/bin:$PATH" \
  /usr/bin/python3 tests/native/gtk-smoke.py
```

See [ARCHITECTURE.md](ARCHITECTURE.md) for the application design, [TECHNICAL_DECISIONS.md](TECHNICAL_DECISIONS.md) for compatibility evidence, and [ROADMAP.md](ROADMAP.md) for remaining verification.

## GitHub Actions and releases

[CI](https://github.com/viniyuji/daylight/actions/workflows/ci.yml) runs for pull requests into `main` and pushes to `main`. It checks the GTK-free suite on Rust 1.92, runs formatting, Clippy and the headless desktop tests (including AVIF and GnomeBG), and attaches a verified Ubuntu 26.04 `amd64` DEB to the workflow run. Tests that require a full GNOME Shell session still use the local harness above.

To release, update the version in `Cargo.toml` and refresh `Cargo.lock` with `cargo update --workspace`. Update `debian/changelog` and `debian/daylight.1`, and add a release entry to `data/io.github.viniyuji.Daylight.metainfo.xml`. On the commit to release, push a matching `vMAJOR.MINOR.PATCH` tag, for example:

```sh
git tag -a v0.1.1 -m "Daylight 0.1.1"
git push origin v0.1.1
```

The release workflow runs CI on the tagged commit and publishes its DEB with generated notes. It uses GitHub Actions' built-in token; no additional secrets are needed.
