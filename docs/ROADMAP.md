# Daylight — Roadmap

Initial scope: an English-language GTK 4 app, native GNOME integration and a DEB package for Ubuntu 26.04 LTS `amd64`. [ARCHITECTURE.md](ARCHITECTURE.md) defines the application design. [TECHNICAL_DECISIONS.md](TECHNICAL_DECISIONS.md) records the test environment, experiments and validation limits.

## 0. Discovery and approval

- [x] Study the macOS Dynamic Desktop experience and distinguish its daily cycle from light and dark themes.
- [x] Inspect the installed Shell, test XML with the native parser and verify the Ubuntu codecs.
- [x] Verify both URI keys and test applying and restoring them in isolated dconf without changing the host desktop.
- [x] Choose the libraries, APIs, project layout, data model and distribution strategy.
- [x] Approve the architecture and implementation scope.

Product decision: the first release has no resident process. GNOME plays the 24-hour schedule on its own. If the local UTC offset changes, the user may need `Realign Schedule`.

## 1. Cargo, domain and GNOME schedule

- [x] Declare and verify Rust 1.92 as the minimum toolchain using the lockfile. Keep the domain and generator testable without GTK.
- [x] Implement IDs, drafts, chronological sorting, time validation, an 86,400-second cycle and a per-collection transition duration.
- [x] Implement and test XML generation, managed paths, midnight wrapping and the publication of immutable revisions.
- [x] Validate the generated XML with GnomeBG, with and without fades, including split static segments.

Acceptance: a valid schedule covers exactly 24 hours and the target GNOME parser reads every segment. An invalid schedule, or one that refers to a missing asset, cannot be applied.

## 2. Library, imports and editor

- [x] Implement a versioned JSON catalog with atomic writes and collection creation, editing and deletion.
- [x] Import JPEG, PNG, WebP and AVIF where supported. Verify decoding, copy the originals and generate thumbnails. Allow swapping, replacing and removing assignments, with per-file errors and cancellation.
- [x] Deliver the libadwaita window with a library, preview, time and transition controls, and an applied revision indicator. Keep `Save` and `Apply` separate.
- [x] Test invalid catalogs, revision conflicts, duplication, deleted sources, cleared caches, invalid contents, mismatched extensions and all four codecs on Ubuntu.
- [ ] Extend coverage to disk exhaustion, large images, EXIF orientation, keyboard navigation and smaller window sizes.

Acceptance: a collection can be created, filled, rearranged and reopened with its source files deleted. A failed import does not corrupt the collection or replace its previous image.

## 3. Activation, compatibility and restoration

- [x] Implement the GIO adapter with schema, key and permission detection, change notifications, batched writes, snapshots and pending-operation recovery.
- [x] Test a simulated backend, the in-memory backend and writes and restores to real dconf on a private D-Bus. Cover realignment, daylight saving time, external changes, locked keys and write verification failures in automated tests.
- [x] Exercise switches on GNOME 50.1 Wayland with and without a fade and without changing the host clock. Observe the AVIF and JPEG calls to the compositor with the editor closed.
- [ ] Extend visual verification to physical displays, multiple monitors, suspend and resume, and theme changes during playback.

Acceptance: the desktop changes phase after Daylight closes. Switching themes does not change the phase or show a different wallpaper. Daylight detects wallpaper changes made outside the app and does not roll them back automatically.

## 4. DEB, documentation and release

- [x] Add a launcher, SVG icons, AppStream metadata and Debian packaging, without autostart.
- [x] Build the DEB offline on Ubuntu 26.04 with debhelper, Cargo and vendored dependencies. Verify the launcher and AppStream metadata and check the package with Lintian.
- [x] Document installation, usage, storage, codecs, schedule realignment and restoration in [README.md](README.md).
- [x] Install and remove the DEB with APT on a clean Ubuntu image without deleting user data. Exercise the launcher and collection, import, apply and restore workflows with the packaged editor.
- [ ] Verify that upgrading preserves user data once a second version is available.

Acceptance: build and tests pass on the reference distribution. The DEB installs and the GNOME launcher starts the app. Package verification covers collection management, imports, automatic switching and restoration in addition to Cargo builds.

## After the first release

Evaluate Ubuntu 24.04, other GNOME versions and `arm64` with an explicit compatibility matrix. Location-based solar schedules can be added independently of manually configured times. Evaluate an automatic realignment helper and sandboxed packaging with tests for both Shell access to managed files and safe restoration of settings.
