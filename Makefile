CARGO ?= cargo
PKG_CONFIG ?= pkg-config
UBUNTU_BUILD_PACKAGES := build-essential pkg-config libgtk-4-dev libadwaita-1-dev \
	libglib2.0-dev libglib2.0-dev-bin libgdk-pixbuf-2.0-dev gsettings-desktop-schemas

.DEFAULT_GOAL := build
.PHONY: build run check check-deps lint test test-core test-live install-live-extension fmt fmt-check deb check-deb-deps clean

build run check lint test: check-deps

check-deps:
	@if ! $(PKG_CONFIG) --print-errors --exists 'gtk4 >= 4.10' 'libadwaita-1 >= 1.5' || \
		! command -v glib-compile-resources >/dev/null; then \
		printf '%s\n' 'Daylight could not find the native build dependencies. On Ubuntu, run:' \
			'  sudo apt install $(UBUNTU_BUILD_PACKAGES)' \
			'See docs/README.md for build requirements.' >&2; \
		exit 1; \
	fi

build:
	$(CARGO) build --locked

run:
	$(CARGO) run --locked

check:
	$(CARGO) check --locked --all-targets

lint: fmt-check
	$(CARGO) clippy --locked --all-targets --all-features -- -D warnings

test:
	$(CARGO) test --locked

test-core:
	$(CARGO) test --locked --no-default-features

test-live: check-deps
	/usr/bin/python3 tests/native/session.py -- gjs -m tests/native/verify-player.js
	$(CARGO) test --locked --test native -- --ignored --exact live_wallpaper_private_session --nocapture
	$(CARGO) test --locked --test native -- --ignored --exact live_framebuffer_edges_private_session --nocapture

# Like the DEB, install the companion without enabling any Shell extension.
install-live-extension:
	@set -eu; \
	uuid=daylight-live@viniyuji.github.io; \
	dest="$${XDG_DATA_HOME:-$$HOME/.local/share}/gnome-shell/extensions/$$uuid"; \
	install -d "$$dest"; \
	install -m 0644 data/gnome-shell/extensions/$$uuid/*.js data/gnome-shell/extensions/$$uuid/metadata.json "$$dest"

fmt:
	$(CARGO) fmt --all

fmt-check:
	$(CARGO) fmt --all -- --check

check-deb-deps:
	@if ! command -v dpkg-checkbuilddeps >/dev/null || \
		! command -v dpkg-buildpackage >/dev/null; then \
		printf '%s\n' 'The DEB build needs dpkg-dev. On Ubuntu, run:' \
			'  sudo apt install build-essential' >&2; \
		exit 1; \
	fi
	@if ! dpkg-checkbuilddeps debian/control; then \
		printf '%s\n' 'Install the DEB build dependencies from this checkout:' \
			'  sudo apt-get build-dep .' \
			'Rust installed through rustup does not satisfy Debian package dependencies.' >&2; \
		exit 1; \
	fi

# Stage the source because debian/rules cleans its local target directory.
deb: check-deb-deps
	@set -eu; \
	mkdir -p target/dist; \
	stage=$$(mktemp -d target/daylight-deb.XXXXXX); \
	trap 'rm -rf -- "$$stage"' EXIT; \
	trap 'exit 1' HUP INT TERM; \
	mkdir "$$stage/source"; \
	cp -R Cargo.toml Cargo.lock build.rs LICENSE Makefile docs data debian src tests "$$stage/source/"; \
	(cd "$$stage/source" && $(CARGO) vendor --locked --quiet vendor >/dev/null && dpkg-buildpackage -us -uc -b); \
	mv -f -- "$$stage"/*.deb target/dist/; \
	printf '%s\n' 'Package saved to target/dist/'

clean:
	$(CARGO) clean
