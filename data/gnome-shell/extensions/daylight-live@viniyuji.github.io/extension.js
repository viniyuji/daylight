// SPDX-License-Identifier: GPL-3.0-only
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import {getLoginManager} from 'resource:///org/gnome/shell/misc/loginManager.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {BackgroundMirrors} from './backgrounds.js';
import {GenerationWatch, selectedWallpaper} from './generation.js';

const TITLE = 'Daylight Live Wallpaper';

class Connections {
    _ids = [];

    add(object, signal, callback) {
        this._ids.push([object, object.connect(signal, callback)]);
    }

    clear() {
        for (const [object, id] of this._ids)
            object.disconnect(id);
        this._ids = [];
    }
}

class Renderer {
    constructor(helper, {path, poster}, onFailure) {
        this._argv = ['/usr/bin/gjs', '-m', helper, path];
        if (poster)
            this._argv.push(poster);
        this._onFailure = onFailure;
        this._signals = new Connections();
        this._warming = new Connections();
        this._deadline = 0;
        this._parkId = 0;
        this._client = null;
        this._child = null;
        this._window = null;
        this._mirrors = null;
    }

    start() {
        this._signals.add(global.display, 'window-created', (_display, window) => {
            try {
                if (this._client?.owns_window(window))
                    this._claim(window);
            } catch (error) {
                this._onFailure(error);
            }
        });
        const launcher = new Gio.SubprocessLauncher({flags: Gio.SubprocessFlags.NONE});
        try {
            launcher.setenv('GDK_BACKEND', 'wayland', true);
            this._client = Meta.WaylandClient.new_subprocess(global.context, launcher, this._argv);
            this._child = this._client.get_subprocess();
        } finally {
            launcher.close();
        }

        this._child.wait_async(null, (child, result) => {
            child.wait_finish(result);
            if (child === this._child) {
                this._child = null;
                this._onFailure(new Error('Video renderer exited'));
            }
        });
        this._deadline = GLib.timeout_add_seconds_once(GLib.PRIORITY_DEFAULT, 20, () => {
            this._deadline = 0;
            this._onFailure(new Error('Video renderer did not supply a playable surface'));
        });
    }

    _claim(window) {
        // window-created precedes Mutter's focus-on-map decision and even the
        // xdg_toplevel title. Trust the Wayland connection, never a title alone.
        window.hide_from_window_list();
        window.set_type(Meta.WindowType.DOCK);
        const source = window.get_compositor_private();
        source.opacity = 0;
        Shell.util_set_hidden_from_pick(source, true);
        if (this._window)
            throw new Error('Unexpected second renderer toplevel');
        this._window = window;
        this._signals.add(window, 'unmanaging', () => this._onFailure(null));
        this._signals.add(window, 'notify::title', () => this._syncSurface());
        this._signals.add(window, 'notify::mapped', () => this._syncSurface());
        this._syncSurface();
    }

    _syncSurface() {
        if (!this._window.mapped || this._window.title !== TITLE) {
            if (this._mirrors)
                this._onFailure(null);
            return;
        }
        if (this._mirrors)
            return;
        try {
            const source = this._window.get_compositor_private();
            if (!source)
                return;
            // Clone the whole window actor: Mutter counts its mapped clones
            // to keep a hidden video surface unsuspended, including in Activities.
            this._mirrors = new BackgroundMirrors(source, this._onFailure);
            this._mirrors.start();
            // Inhibiting before Mutter first shows the surface leaves a 0x0
            // texture forever. Give the invisible, non-focusable dock one frame,
            // then inhibit normal display, including during workspace animations.
            const texture = source.get_texture();
            const park = () => {
                const [, width, height] = texture.get_preferred_size();
                // In Activities the original window group is unmapped even
                // though Mutter has shown the window and initialized its buffer.
                if (!width || !height || this._window.is_hidden() || this._parkId)
                    return;
                this._warming.clear();
                // Changes to showing state inside Mutter's own visibility queue
                // can be lost. Park only after that queue has finished.
                this._parkId = GLib.idle_add_once(GLib.PRIORITY_DEFAULT_IDLE, () => {
                    this._parkId = 0;
                    this._window.inhibit_mapped();
                    this._clearDeadline();
                });
            };
            this._warming.add(source, 'first-frame', park);
            this._warming.add(texture, 'size-changed', park);
            this._warming.add(this._window, 'shown', park);
            park();
        } catch (error) {
            this._onFailure(error);
        }
    }

    _clearDeadline() {
        if (this._deadline)
            GLib.Source.remove(this._deadline);
        this._deadline = 0;
    }

    destroy() {
        this._clearDeadline();
        if (this._parkId)
            GLib.Source.remove(this._parkId);
        this._parkId = 0;
        this._warming.clear();
        this._signals.clear();
        this._mirrors?.destroy();
        this._mirrors = null;
        // Do not uninhibit a dying helper: that would expose a normal window in
        // the interval between force_exit() and Wayland processing its disconnect.
        this._child?.force_exit();
        this._child = null;
        this._window = null;
        this._client = null;
    }
}

export default class DaylightLive extends Extension {
    enable() {
        if (!global.context.get_wayland_compositor())
            return;
        this._signals = new Connections();
        this._settings = new Gio.Settings({schema_id: 'org.gnome.desktop.background'});
        this._power = Gio.PowerProfileMonitor.dup_default();
        this._login = getLoginManager();
        const sync = () => this._sync();
        for (const key of ['picture-uri', 'picture-uri-dark', 'picture-options'])
            this._signals.add(this._settings, `changed::${key}`, sync);
        this._signals.add(this._power, 'notify::power-saver-enabled', () => this._syncPlayback());
        this._signals.add(this._login, 'prepare-for-sleep', sync);
        this._signals.add(Main.sessionMode, 'updated', sync);
        if (Main.screenShield)
            this._signals.add(Main.screenShield, 'locked-changed', sync);
        this._signals.add(Main.layoutManager, 'monitors-changed', sync);
        this._signals.add(global, 'shutdown', () => this.disable());
        this._sync();
    }

    _sync() {
        const paused = Main.sessionMode.isGreeter || Main.sessionMode.isLocked ||
            Main.screenShield?.locked || this._login.preparingForSleep;
        const wallpaper = !paused && Main.layoutManager.monitors.length > 0
            ? selectedWallpaper(this._settings) : null;
        // The player belongs to the applied wallpaper, not to an output.
        // Shell rebuilds background actors on layout changes; each new actor
        // gets a view of the existing surface without seeking or restarting it.
        const key = wallpaper?.get_uri() ?? null;
        if (key === this._key)
            return;
        this._key = key;
        this._watch?.destroy();
        this._watch = null;
        this._video = null;
        this._syncPlayback();
        if (wallpaper) {
            this._watch = new GenerationWatch(wallpaper, video => {
                this._video = video;
                this._syncPlayback();
            });
            this._watch.start();
        }
    }

    _syncPlayback() {
        // Keep watching this generation while its power policy pauses playback.
        // Cache the attempted selection even after an error: redundant signals
        // (including power changes for default-allowed video) must not respawn it.
        const wanted = this._video &&
            (this._video.playInPowerSaver || !this._power.get_power_saver_enabled())
            ? this._video : null;
        if (this._attempted === wanted)
            return;
        this._attempted = wanted;
        this._stopRenderer();
        if (!wanted)
            return;
        const renderer = new Renderer(`${this.path}/player.js`, wanted, error => {
            if (this._renderer !== renderer)
                return;
            this._stopRenderer();
            if (error)
                console.warn(`Daylight Live: ${error.message}`);
        });
        this._renderer = renderer;
        try {
            renderer.start();
        } catch (error) {
            this._stopRenderer();
            console.warn(`Daylight Live: ${error.message}`);
        }
    }

    _stopRenderer() {
        const renderer = this._renderer;
        this._renderer = null;
        renderer?.destroy();
    }

    disable() {
        this._signals?.clear();
        this._signals = null;
        this._watch?.destroy();
        this._watch = null;
        this._stopRenderer();
        this._key = null;
        this._video = null;
        this._attempted = null;
        this._settings = null;
        this._login = null;
        this._power = null;
    }
}
