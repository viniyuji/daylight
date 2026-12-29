# Daylight — Architecture

Status: implemented for Ubuntu 26.04 LTS and GNOME. For compatibility evidence, versions and limitations, see [TECHNICAL_DECISIONS.md](TECHNICAL_DECISIONS.md). For test coverage and remaining work, see [ROADMAP.md](ROADMAP.md).

## Experience and scope

macOS Dynamic Desktop uses images of the same scene under different lighting. In Dynamic mode, it updates the wallpaper as the day progresses at the user's location. This is distinct from choosing a light or dark wallpaper based on the theme or shuffling photos. Daylight follows the same setup flow: choose a collection, preview the sequence and apply it once. GNOME keeps playing the schedule even when the editor is closed.

The first release uses local times defined per collection. It does not import Apple's images or proprietary formats, use geolocation, or copy the macOS interface. The GNOME theme does not determine the phase of the day. The English-language interface offers a collection library, a preview, a four-period editor, and `Apply` and `Restore Previous Wallpaper` actions. The preview indicates the scheduled phase or transition; it does not confirm what the compositor has rendered.

## Components and model

- `domain`: collections, identifiers, phases, times and 24-hour schedule calculation. This Rust code does not depend on GTK, GLib or the wall clock.
- `application`: collection management and wallpaper activation and restoration. The clock and desktop settings are interfaces that tests can substitute. The catalog and assets use a `Store` with configurable paths.
- `storage`, `images` and `gnome`: filesystem, image decoding, XML generation and GSettings adapters. The generator takes a validated schedule and checked paths; it does not configure the desktop.
- `ui`: GTK 4/libadwaita. The window shows the application state and invokes use cases. I/O, decoding and settings synchronization run off the UI thread; GTK widgets stay on the main context.

A collection has an `id`, a nonempty name, a description, a revision and a media type chosen at creation. `images` has a transition duration and four fixed slots (`Dawn`, `Day`, `Dusk`, `Night`); `video` has one local video reference and a power preference. The types have separate editors and validation. Either type can be saved as an incomplete draft, including a video collection after its reference has been removed.

Applying an image collection requires all four images, distinct start times and available files. The same image can occupy more than one slot. The preview follows chronological order. Reordering images swaps their slot assignments without changing the times or phase names. Duplicating either kind copies its settings and references under a new ID. Saving never changes an already applied revision.

### Video collections

Applying a video collection decodes one frame of the local video with GStreamer, writes `poster.jpg` and snapshots `live_video` and `play_in_power_saver` in its manifest. GNOME receives the JPEG URI directly. No image import, slideshow XML, time calculation or schedule realignment is involved. If decoding fails, the staging directory is discarded before changing GNOME. The video is referenced in place and Daylight never copies or deletes it. After applying, GNOME can display the poster even if the video disappears.

On GNOME Shell 50 Wayland, the optional extension reads only the manifest belonging to the generation selected by **both** URI keys. For a typed collection, only a `video` manifest selected through its `poster.jpg` starts a player. It also recognizes untagged, already-applied legacy XML generations until the user applies something new. The extension does not write wallpaper settings, read drafts or keep the editor running. One muted player supplies the full frame. Each monitor’s desktop and Activities backgrounds display a centered, clipped clone of the same surface. Adding or removing a monitor changes the views, not the decoder or its playback position, as long as a display remains. With no player, GNOME renders the underlying wallpaper. The editor uses GNOME Extensions’ D-Bus interface for discovery and explicit enablement.

The applied manifest also snapshots `play_in_power_saver` (default `true`). When it is `false`, the extension follows GIO’s power-profile monitor and removes the video while Power Saver is active. Neither setting changes the system power profile. Lock and suspend always stop the player.

`Restore & Delete` restores only the settings Daylight still owns, even if only the image fit remains. If restoration fails, the collection stays in the library. If all settings were changed externally, deletion clears the collection's activation record without writing to GNOME. Neither path removes files GNOME may still need.

## Import and persistence

1. Select one or more files with `GtkFileDialog`. Accept only regular local files and copy their bytes to a private temporary file in managed storage. Enforce a size limit during the copy and process files one at a time, with cancellation and per-file errors.
2. Detect the format from the contents, independent of the extension. Limit dimensions and pixel count, finish decoding with GdkPixbuf, and record the verified dimensions. Generate a proportional PNG thumbnail that respects image orientation and keep the original without recompression. JPEG, PNG and WebP are supported on the reference system, with AVIF available where the installed loader can decode it. The wallpaper uses a static frame; it does not play animations embedded in image files.
3. Publish the original under a unique ID and an extension derived from its format, without overwriting existing files. Update the catalog only after the original is available. Generate or recover cached thumbnails from the managed originals. A failed import leaves the existing slot assignment intact, including when replacing an image. None of these operations need the source path after import.

The version 2 JSON catalog tags each collection with `kind`. A version 1 collection without a video becomes an image collection. A version 1 video keeps the old ID and revision. If it also had assigned images, a separate image collection preserves the schedule, assignments and fades. Migration validates and atomically saves the new catalog under the library lock without changing the wallpaper, media files or restore snapshot. An unreadable or unsupported catalog is not overwritten. New directories are private (`0700`), and sensitive files use `0600`. Writes use a temporary file on the same filesystem, `sync_all`, atomic rename and directory synchronization.

JSON metadata has a 32 MiB limit on reads and writes. Daylight checks the serialized file size before replacing the previous version, so an oversized save leaves the existing catalog readable.

The first release does not collect orphaned files. It retains imported images and published revisions, including after collection deletion. Any future cleanup must check references in the library, the current GNOME configuration, the restore snapshot and pending operations. A lost thumbnail can be regenerated; a lost managed original cannot.

## Scheduling and GNOME XML

1. Validate `HH:MM` (`00:00`–`23:59`) at minute granularity, convert to seconds since midnight and sort the times. For each start `s[i]`, the interval is `s[i+1] - s[i]`; for the last, use `s[0] + 86400` as the next start. The sum is always `86400` seconds.
2. A period's start time is when its image is scheduled to be fully visible. With a per-collection transition duration `T` in whole seconds, each interval starts with `interval - T` static seconds and ends with a `T`-second crossfade into the next image. Require `0 ≤ T < shortest interval`, including the interval that crosses midnight, so every still frame has positive duration. `T = 0` omits transitions. The last segment connects to the first.
3. Generate UTF-8 `<background>` XML with `<starttime>` (year, month, day, hour, minute and second), `<static>` (`duration`, `file`) and `<transition type="overlay">` (`duration`, `from`, `to`). Durations are in seconds, independent of locale. XML contains absolute filesystem paths, not URIs. Escape paths as XML text and reject paths that are unrepresentable, missing, unreadable or outside the managed root. GSettings receives the local `file://` URI of the **XML**, built with `gio::File::for_path(...).uri()`.
4. Anchor `<starttime>` to the first phase on a local date when that time is unambiguous and uses the offset in effect when applying. If the current day has an offset transition, use a nearby date that meets these conditions. Playback repeats in cycles of `86400` seconds; the Shell does not recalculate local wall-clock times each day. If the current offset differs from the recorded offset, the editor offers `Realign Schedule`. It re-anchors the applied XML in a new generation with the same revision, image paths and segments, without applying saved edits or changing the restore snapshot. Realignment requires that GNOME still uses the Daylight settings being managed. No background service runs.

For example, the test schedule `05:30`, `07:00`, `17:30` and `19:00` yields `5400`, `37800`, `5400` and `37800` seconds. With `T=120`, each interval trades 120 static seconds for 120 seconds of crossfade. The total is still 24 hours, and the fade into Night is scheduled to begin at 18:58. These times are test inputs, not product defaults.

GNOME Shell 50.1 samples the slideshow at intervals that depend in part on the duration of the current static segment. To avoid delays of several minutes, the generator splits long stills into consecutive blocks using the same file. For `d > 63 s`, it reserves a tail of `1 + ceil(d/63)` seconds and repeats the rule on that tail only. The last block lasts at most 63 seconds, and each tail is longer than the preceding block's nominal polling interval. The property was checked for every duration in the cycle. Display latency still depends on the compositor and image loading.

Applying an image collection publishes an immutable `wallpaper.xml` in a new directory. Daylight updates GSettings after publishing the XML and manifest and checking that GIO recognizes the XML as `application/xml`. Video generations instead publish `poster.jpg` and check for `image/jpeg`. Nothing rewrites a wallpaper in use. The Appearance catalog (`<wallpapers>`) is a separate format and is not required.

## Activation and restoration

Daylight discovers `org.gnome.desktop.background` and its keys through `SettingsSchemaSource`. It checks for `org.gnome.Shell` on the session D-Bus and distinguishes the real backend from a test-only in-memory backend. It writes the same `file://` URI to `picture-uri` and `picture-uri-dark` without changing the theme. It preserves `picture-options` and other settings. If `picture-options=none` hides the wallpaper, Daylight asks before changing the fit setting and includes that key in the snapshot if it changes it. If GNOME, its schema or write access to the required keys is unavailable, the library remains usable and the editor explains why `Apply` is disabled. It does not fall back silently to a static image.

1. Before the first activation, record each key's explicit value (`Some` or unset) and its effective value for conflict detection. When switching collections while Daylight still controls the settings, keep the original snapshot and add only newly managed keys. After an external override, an explicit activation starts a new restore chain from the current settings.
2. Persist a pending operation with the immediately preceding state, the target values, the generation and the snapshot. Check the current values and `is_writable` again just before writing. Batch updates with `GSettings::delay` and `apply`; use `revert` if a setter fails. Since `apply` does not confirm the backend write, call `sync` and read again from a settings instance without `delay`. Mark the collection active only after confirming the target values.
3. Connect the `changed` signal and then perform the initial read. When a managed key diverges, show `Wallpaper changed outside Daylight` without reactivating the collection. Respect changes to unmanaged keys such as image fit and tell the user if the wallpaper is hidden. Recheck when starting or returning to the editor even if there was no signal. The collection list distinguishes saved, applied and externally overridden revisions.
4. `Restore Previous Wallpaper` restores the original value or calls `reset` if the key had no explicit value. Restore only keys whose values still match the last Daylight write. If a key has changed externally, report the conflict and offer to restore only the remaining keys. If a previous local image is no longer readable, keep the current wallpaper and explain why it cannot be restored.

A GSettings transaction neither includes the filesystem nor provides compare-and-set against other applications. After an interruption, compare the actual settings with the before and target values. If they match the target, complete the record; if they match the before values, discard the attempt. If they are mixed or unknown, retain files, record the conflict and do not write wallpaper settings on startup. Re-reading also prevents reporting success after a rejected write, though it cannot eliminate every race with external writers.

## Repository and data layout

A single Cargo package provides the `daylight` library and executable. The default `desktop` feature enables the GTK/GIO/GdkPixbuf bindings and native adapters. `--no-default-features` lets you test the domain, persistence and schedule/XML serialization without GTK. `io.github.viniyuji.Daylight` is the ID of the app, launcher, icon and AppStream component.

```text
daylight/
├── Cargo.toml, Cargo.lock, build.rs, Makefile, LICENSE
├── docs/
│   └── README.md, ROADMAP.md, ARCHITECTURE.md, TECHNICAL_DECISIONS.md
├── src/
│   ├── main.rs, lib.rs
│   ├── domain/         # collection.rs, schedule.rs
│   ├── application/    # ports.rs, collections.rs, wallpaper.rs
│   ├── storage/        # library.rs, assets.rs, session.rs, atomic.rs
│   ├── images/         # import.rs
│   ├── gnome/          # pure slideshow.rs, plus clock.rs and settings.rs
│   └── ui/             # window.rs, editor.rs
├── data/
│   ├── daylight.gresource.xml
│   ├── ui/             # window.ui, collection-editor.ui
│   ├── icons/hicolor/  # app and symbolic SVG icons
│   ├── io.github.viniyuji.Daylight.desktop
│   └── io.github.viniyuji.Daylight.metainfo.xml
├── tests/
│   ├── fixtures/       # small, original image samples
│   ├── xml.rs, storage.rs, wallpaper.rs, native.rs
│   └── native/         # GNOME parser, GTK editor and private GNOME session
└── debian/
    ├── control, rules, changelog, copyright, daylight.install, README.source
    └── source/format
```

```text
$XDG_DATA_HOME/daylight/                  # default: ~/.local/share/daylight
├── library.json
├── library.lock                         # serializes local operations
├── assets/<asset-id>.<ext>
└── generated/<generation-id>/
    ├── wallpaper.xml OR poster.jpg       # image schedule OR extracted video frame
    └── manifest.json                    # revision and type-specific applied settings
$XDG_STATE_HOME/daylight/session.json     # default: ~/.local/state/daylight; snapshot and journal
$XDG_CACHE_HOME/daylight/thumbs/<asset-id>.png
                                         # default: ~/.cache/daylight; regenerable
```

The DEB installs the executable in `/usr/bin`, the launcher in `/usr/share/applications`, the icons in `/usr/share/icons/hicolor` and AppStream metadata in `/usr/share/metainfo`. No package script changes the wallpaper or removes personal data. GNOME and Daylight run as the same user and access the host filesystem. Flatpak and Snap would need separate validation: a path visible only to a sandboxed process will not work for the Shell.
