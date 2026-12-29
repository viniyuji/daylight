# Daylight — Environment and technical decisions

Investigation date: December 28, 2026. The first release targets Ubuntu 26.04 LTS with GNOME. Tests that write settings use isolated backends. They did not alter the user's desktop preferences or install the package on the host.

## Reference environment

- Ubuntu 26.04.1 LTS (`resolute`), `amd64`, kernel `7.0.0-56-generic`. The `ubuntu:GNOME` session runs on Wayland. The running Shell reports `50.1` via `org.gnome.Shell.ShellVersion`; the `gnome-shell` package is `50.1-0ubuntu1.5`, Mutter is `50.1-0ubuntu2.6` and GNOME Settings is `50.3-0ubuntu0.3`.
- GLib/GIO `2.88.0`, GTK `4.22.4`, libadwaita `1.9.1`, GdkPixbuf `2.44.5` and Glycin/loaders `2.1.5`. The `GnomeBG` GI `4.0` namespace is provided by `libgnome-bg-4-2t64` `44.5-1ubuntu1`. `GnomeDesktop` is a different namespace. The Shell uses `GnomeBG.BGSlideShow` for wallpaper XML.
- Host Rust and Cargo were `1.97.1` via rustup. `pkg-config` found GLib, GIO and GdkPixbuf, but the host lacked `libgtk-4-dev` and `libadwaita-1-dev`. Both are available from Ubuntu APT, as is Rust `1.93.1`, which is above the minimum. The host had `dpkg-buildpackage`, `dpkg-shlibdeps`, `desktop-file-validate` and `appstreamcli`, but not debhelper or Lintian.
- `org.gnome.desktop.background` exposed both `picture-uri` and `picture-uri-dark` as writable string keys. The session had `picture-options=zoom` and `color-scheme=prefer-dark`. The session bus exposed `org.gnome.Shell` and `ca.desrt.dconf`. The observed default backend was `DConfSettingsBackend`; setting `GSETTINGS_BACKEND=memory` selected `GMemorySettingsBackend`. The XDG data, state and cache roots existed with mode `0700`. This does not guarantee free space or access at the final destination.

## Evidence and scope

**Apple.** The [Mojave release](https://www.apple.com/newsroom/2018/09/macos-mojave-is-available-today/) introduced a sequence of the same landscape under changing light, from dawn to night. In the [Apple user guide](https://support.apple.com/guide/mac-help/wallpaper-settings-mchlp1103/mac), `Dynamic` changes gradually based on time and location. `Automatic` instead follows the appearance setting, and `Light (Still)` and `Dark (Still)` do not play a sequence. Daylight takes inspiration from the visual continuity and the one-time setup. The first release uses user-supplied images and times; it does not calculate solar times or import Apple bundles.

**Installed Shell code.** The `/org/gnome/shell/ui/background.js` resource in `/usr/lib/gnome-shell/libshell-18.so` reads the URI for the current theme, skips the wallpaper when the style is `none`, recognizes a slideshow by its `application/xml` MIME type, loads it with `GnomeBG.BGSlideShow` and calls Mutter's `set_blend` during transitions. The Shell watches files, handles resume from suspend and listens for time-zone notifications. That does not make a fixed-length cycle automatically follow local wall-clock time. See [GNOME Shell 50.1](https://gitlab.gnome.org/GNOME/gnome-shell/-/blob/50.1/js/ui/background.js) and [GnomeBG 44.5](https://gitlab.gnome.org/GNOME/gnome-desktop/-/blob/44.5/libgnome-desktop/gnome-bg/gnome-bg-slide-show.c).

**Real XML.** The installed parser read `/usr/share/backgrounds/contest/resolute.xml` from `ubuntu-wallpapers-resolute`, which has 42 segments and a duration of 37,800 seconds. This is a known-good format sample, not a 24-hour schedule. On the reference machine, the `resolute-wallpapers.xml` catalog points to a missing `/usr/share/backgrounds/resolute.xml`; the test read the file under `contest/` directly. Daylight does not depend on the system catalog.

**Experiments.**

- `GnomeBG.BGSlideShow` read an 86,400-second Dawn, Day, Dusk and Night cycle. Tests covered a still without fade and the midpoint of a 120-second fade, including Night → Dawn. GIO reported `application/xml`; the local URI round-tripped, and the parser preserved a path containing a space, `&`, `<`, `>`, `#`, `%` and Unicode. It rejected malformed or empty XML but accepted well-formed XML that pointed to a missing image. Parser validation does not replace checking the assets.
- In `America/New_York`, the parser anchored the cycle to `2026-03-07 07:00 −05:00`; one 86,400-second cycle ended at `2026-03-08 08:00 −04:00`. This confirms drift from local wall-clock time after an offset change. The Shell 50.1 polling interval is `max(1 s, segment_duration / (255 / 4))`, including for static segments. An unsplit 10-hour still can go more than nine minutes between polls. Splitting a still into at most three blocks was checked mathematically. The native parser accepted a 16-segment XML with split stills, including when its anchor was in the future. Actual display latency was not measured.
- A GSettings `memory` test verified `delay/apply`, notifications, reads and restoration of unset values. Another test used `dbus-run-session` with its own `HOME`, dconf profile and XDG paths. It wrote and restored both URIs in real dconf, and a separate reader process confirmed the changes. No tests wrote to the host desktop's dconf.
- The test used small static JPEG, PNG, WebP and AVIF images. GdkPixbuf identified and decoded all four, with the expected dimensions and thumbnails. They also decoded with `Gly.Loader` and `Gly.Image.next_frame`, the same components [Mutter 50.1](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.1/src/compositor/meta-background-image.c) uses to load wallpaper images. Invalid data was rejected. These samples do not cover every profile, orientation or format variant.

### Daylight 0.1.0 verification

- **Toolchain:** `cargo check --locked --all-targets` passed with Rust 1.92.0 and native Ubuntu 26.04 libraries. The build and native test suite used Rust 1.93.1. Formatting, Clippy with `-D warnings` and the GTK-free test suite passed.
- **Importer:** the Daylight importer handled all four fixtures, including AVIF. It kept the original bytes and regenerated a thumbnail after both the source and cache entries were deleted. It rejected non-image data with an `.avif` extension and a truncated PNG, and honored cancellation.
- **XML and settings:** GnomeBG 4.0 read Daylight's 16-segment XML (four fades) and 12-segment XML (no fades), each totaling 86,400 seconds. The GIO adapter passed tests in memory and against real dconf under GNOME Shell 50.1 Wayland with a virtual monitor, a private D-Bus and disposable XDG paths. A separate process confirmed both URIs in dconf. Restoration returned the effective values and left previously unset keys unset.
- **Playback:** with the editor closed, a test observer saw the Shell hand an AVIF and then a JPEG to Mutter. With the default appearance, calls during a 12-second fade included blending. With `prefer-dark`, the switch configured without fades was direct. The calls to set the static JPEG arrived approximately 0.97 s and 0.46 s after the phase boundary, respectively. These are measurements of compositor calls, not physical display latency. The observer extension is test-only and does not ship with the DEB.
- **Distribution:** `dpkg-buildpackage -us -uc -b` built the DEB with networking disabled after `cargo vendor --locked`. `desktop-file-validate`, `appstreamcli validate --no-net` and `lintian` passed. APT resolved dconf and Glycin and installed and removed the DEB on a clean `ubuntu:26.04` image. The test checked `daylight --version`, the installed desktop resources and preservation of personal data.
- **Packaged editor:** the private Wayland session launched the executable through the desktop entry extracted from the DEB. The test created, edited, duplicated and deleted collections, imported all four formats through the GNOME file picker, removed the source files and applied the collection. It verified full restoration and confirmed that a partial restore preserved an external change to one URI.

To repeat the read-only host checks:

```sh
gnome-shell --version
busctl --user get-property org.gnome.Shell /org/gnome/Shell org.gnome.Shell ShellVersion
gresource extract /usr/lib/gnome-shell/libshell-18.so /org/gnome/shell/ui/background.js
gsettings writable org.gnome.desktop.background picture-uri
gsettings writable org.gnome.desktop.background picture-uri-dark
/usr/bin/python3 -c 'import gi; gi.require_version("GnomeBG", "4.0"); from gi.repository import GnomeBG; s = GnomeBG.BGSlideShow.new("/usr/share/backgrounds/contest/resolute.xml"); assert s.load(); print(s.get_num_slides(), s.get_total_duration())'
```

## Dependencies

The versions below were verified against the [official Cargo index](https://index.crates.io/config.json), excluding prereleases and yanked versions. The minimum Rust version is `1.92`, as declared by `gtk4` and that gtk-rs series. `Cargo.lock` pins the dependency graph.

- [`gtk4` 0.11.5](https://crates.io/crates/gtk4), with `v4_10`: native GTK and [`FileDialog::open_multiple_future`](https://gtk-rs.org/gtk4-rs/stable/latest/docs/gtk4/struct.FileDialog.html), available starting in GTK 4.10. The app does not require the host's newest GTK APIs.
- [`libadwaita` 0.9.2](https://crates.io/crates/libadwaita), with `v1_5`: uses `gtk4` 0.11 and `glib`/`gio` 0.22. `NavigationSplitView` is available since 1.4 and `AlertDialog` since 1.5. GTK Builder/GResource uses `glib-compile-resources` at build time, with no Electron, webview, Blueprint or additional runtime.
- [`gio` 0.22.11](https://crates.io/crates/gio) and [`glib` 0.22.11](https://crates.io/crates/glib): schema lookup, GSettings, URIs, local time, time zones and XDG. Rust's [`SettingsExt`](https://gtk-rs.org/gtk-rs-core/stable/latest/docs/gio/prelude/trait.SettingsExt.html) provides `delay`, `apply`, `revert`, `is_writable`, `user_value`, `reset` and `connect_changed`. Connect before the initial read, as described in the [signal documentation](https://docs.gtk.org/gio/signal.Settings.changed.html). The clock adapter uses `glib::DateTime` and `TimeZone` without another date/time dependency.
- [`gdk-pixbuf` 0.22.11](https://crates.io/crates/gdk-pixbuf): [`PixbufLoader`](https://docs.gtk.org/gdk-pixbuf/class.PixbufLoader.html) provides `write` and `close` for decoding. GdkPixbuf also reports dimensions, scales images and writes PNG thumbnails. Ubuntu's GdkPixbuf 2.44 already depends on Glycin and the relevant loaders, so Daylight does not ship its own codecs. The `image` 0.25.10 crate was considered; its `avif` feature encodes AVIF, whereas `avif-native` adds decoding dependencies. Real AVIF availability is checked through tests.
- [`serde` 1.0.230](https://crates.io/crates/serde), with `derive`, and [`serde_json` 1.0.157](https://crates.io/crates/serde_json): versioned metadata. A locked JSON catalog suffices for a local single-user library, without SQLite or a server.
- [`quick-xml` 0.43.0](https://crates.io/crates/quick-xml): `Writer` escapes text and `Reader` checks the generated structure. Daylight emits a known subset of XML and does not use DTDs, external entities or user-supplied XML.
- [`tempfile` 3.27.0](https://crates.io/crates/tempfile): staging in a managed directory and `persist_noclobber` for assets and revisions. Daylight synchronizes the file and directory itself; `persist` alone does not guarantee durability. `std::fs::File` provides local locking.

GnomeBG, GI and Python are dependencies of the native tests, not the Daylight executable. The app does not link against the Shell or Mutter's private ABI. Local build dependencies include Rust/Cargo, a compiler and linker (`build-essential`), `pkg-config`, `libglib2.0-dev`/`libglib2.0-dev-bin`, `libgtk-4-dev`, `libadwaita-1-dev` and `libgdk-pixbuf-2.0-dev`. The DEB uses debhelper, ELF dependencies generated by `dh_shlibdeps`, and an explicit dependency on `gsettings-desktop-schemas`. Ubuntu's native packages provide the codecs. Mutter decodes the managed images even when the editor is closed.

## Decisions and risks

1. **Native playback, no daemon in the first release.** GNOME keeps playing with the editor closed. A time-zone or daylight-saving change can shift the local schedule until it is realigned. The app exposes this limitation and offers reapplication. If automatic realignment becomes a requirement, a session helper can re-anchor the XML when needed, subject to the same settings ownership checks. GNOME would still handle fades.
2. **Rendering precision.** The Shell samples the schedule rather than using one alarm per phase. Splitting the tail of static segments leaves the image and total duration unchanged. Render latency still needs broader testing, including disabled fades, long fades, suspend and resume, multiple monitors and dark appearance. Do not promise second-exact switching.
3. **Shared settings.** A policy can lock GSettings keys, the backend can fail, or another app can write between the last check and the update. Batch writes, re-read, snapshot and journal pending operations. If settings differ, do not restore over an external change. A present schema does not imply write access in the active graphical session.
4. **Persistence, codecs and files.** The GNOME parser does not verify that image paths exist. Validate assets, keep paths stable on the host and publish new revisions. Measure large image imports and test truncated files, special names, orientation, full disks and inaccessible sources. Enabled loaders may limit AVIF compatibility; report decoding failures instead of accepting based on extension. Locking and atomic publication rely on local filesystem behavior and are not assumed for network home directories.
5. **Distribution and isolation.** The first distribution is a native DEB for Ubuntu 26.04 LTS `amd64`. Do not assume compatibility with Ubuntu 24.04, other versions or desktop environments without testing their parsers, codecs and rendering. The [Wallpaper portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Wallpaper.html) provides a request to set an image or file, but no contract for XML with persistent filesystem references or for snapshotting and restoring both keys. A sandbox's [XDG directories](https://specifications.freedesktop.org/basedir-spec/latest/) may also differ from the host's. Flatpak and Snap are outside the first release scope.

## Live wallpaper

The static schedule still needs no companion. For video, GNOME Shell 50.1 loads non-XML URIs as images; neither the background keys nor the wallpaper portal offer continuous video playback. The packaged extension starts a GTK 4 `MediaFile` helper with Mutter's `Meta.WaylandClient`. GStreamer decodes in the helper, not the Shell process. Shell recognizes its own client, keeps the window out of input and task switching, and composites its surface on primary-monitor background actors, including Activities. These Shell hooks are version-specific; the extension declares GNOME 50 only.

On Ubuntu 26.04.1 (`amdgpu`, Radeon 680M), two virtual monitors in a private Wayland session showed moving compositor pixels on the primary and the scheduled still on the secondary, with no editor or player in the task switcher. A 1920×1080/30 H.264 MP4 with AAC continued past its 37.3-second end. The same integration test checks file disappearance, external wallpaper changes, lock-session transitions, restore, and both power policies through a private power-profiles service. These are functional checks, not measurements of physical display timing, battery life or hardware decoding. The personal video is not a repository fixture; `make test-live` generates its own short VP8/WebM by default.

## Separate image and video collections

The collection type is chosen before opening the editor, not inferred from whether a draft currently has a file. Removing the video therefore keeps a video draft; duplicating either type copies only its own settings. The catalog migration preserves both halves of a previously mixed collection without activating either one.

A video needs a native GNOME background for paused playback and secondary monitors. The chosen fallback is a frame from the video itself. On Apply, a short-lived headless GStreamer process prerolls the video without audio and encodes a JPEG. Daylight publishes the poster and video manifest together, then sets the GNOME URIs. The original video is neither copied nor modified. Unlike a slideshow, a poster needs no clock anchor and cannot drift when the time zone changes.

## Live wallpaper on every monitor

Shell no longer passes primary-monitor dimensions to the video helper. An older extension still loaded during a package upgrade can pass them; the helper ignores them. It supplies one uncropped frame at the video’s display aspect ratio, with a 1920-pixel long-edge budget for the shared surface. Each Shell background scales uniformly to fill its own bounds and clips the excess. This avoids cropping twice on mixed landscape and portrait layouts.

For anamorphic video, GTK can report the encoded width and height instead of the display aspect. Apply has already corrected the pixel aspect in the poster, so the helper reads its JPEG dimensions without decoding another video. If there is no poster or the source is newer, the helper uses the paintable’s dimensions.

All monitors share one player and clock, though each additional view still costs compositor work. Display layout changes do not change the applied manifest. The same saved collections, published posters, power preferences and restore snapshots remain usable.

## Repaint the whole scaled frame

On Mutter 50, [`ClutterClone`](https://gitlab.gnome.org/GNOME/mutter/-/blob/50.1/clutter/clutter/clutter-clone.c) scales its source to the clone’s allocation when painting, but reports the source’s unscaled paint volume. For a 1920×1080 video covering a 1920×1200 panel, the crop was correctly centered, but the normal redraw area missed roughly 106 pixels on the right and 120 at the bottom. A fresh screenshot can hide this because a full repaint has the correct geometry.

Keep the clone’s allocation at source size and apply the cover scale as an actor transform. Clutter then transforms the paint volume along with the pixels. The monitor still clips its own centered crop; no extra player, per-frame callbacks, or forced desktop repaints are needed.
