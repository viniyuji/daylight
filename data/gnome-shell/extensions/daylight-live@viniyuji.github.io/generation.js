// SPDX-License-Identifier: GPL-3.0-only
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

const PRIORITY = GLib.PRIORITY_DEFAULT;
const MAX_MANIFEST = 64 * 1024; // Four asset IDs, timing metadata and one local path.
const NOFOLLOW = Gio.FileQueryInfoFlags.NOFOLLOW_SYMLINKS;

export function selectedWallpaper(settings) {
    const uri = settings.get_string('picture-uri');
    if (uri !== settings.get_string('picture-uri-dark') ||
        settings.get_string('picture-options') === 'none')
        return null;

    // Daylight writes GFile.get_uri(). Compare that exact spelling: in particular
    // GFile.new_for_uri() on Linux can silently discard a file:// authority.
    const root = Gio.File.new_for_path(GLib.get_user_data_dir())
        .get_child('daylight').get_child('generated');
    const prefix = `${root.get_uri()}/`;
    if (!uri.startsWith(prefix))
        return null;

    const [id, name] = uri.slice(prefix.length).split('/');
    if (!/^[0-9a-f]{32}$/.test(id) || !['poster.jpg', 'wallpaper.xml'].includes(name) ||
        uri !== `${prefix}${id}/${name}`)
        return null;
    return root.get_child(id).get_child(name);
}

// Use local promise wrappers instead of modifying Shell's shared GIO prototypes.
function asyncIO(object, method, ...args) {
    return new Promise((resolve, reject) => {
        object[`${method}_async`](...args, (source, result) => {
            try {
                resolve(source[`${method}_finish`](result));
            } catch (error) {
                reject(error);
            }
        });
    });
}

async function requireType(file, type, cancel) {
    const info = await asyncIO(file, 'query_info', 'standard::type,standard::size',
        NOFOLLOW, PRIORITY, cancel);
    if (info.get_file_type() !== type)
        throw new Error('Unexpected managed file type');
    return info;
}

async function readManifest(file, cancel) {
    const info = await requireType(file, Gio.FileType.REGULAR, cancel);
    if (info.get_size() > MAX_MANIFEST)
        throw new Error('Oversized manifest');

    const stream = await asyncIO(file, 'read', PRIORITY, cancel);
    try {
        // Check the actual stream as well: short reads and growth after stat are legal.
        const bytes = new Uint8Array(MAX_MANIFEST + 1);
        let length = 0;
        while (length < bytes.length) {
            const chunk = await asyncIO(stream, 'read_bytes', bytes.length - length,
                PRIORITY, cancel);
            if (!chunk.get_size())
                return JSON.parse(new TextDecoder('utf-8', {fatal: true})
                    .decode(bytes.subarray(0, length)));
            bytes.set(chunk.get_data(), length);
            length += chunk.get_size();
        }
        throw new Error('Oversized manifest');
    } finally {
        await asyncIO(stream, 'close', PRIORITY, null);
    }
}

// Watch directory entries, not just open inodes. This also sees atomic replacement,
// rename-away and return of the original basename. Never follow a move to a new name.
export class GenerationWatch {
    constructor(wallpaper, onVideo) {
        this._wallpaper = wallpaper;
        this._onVideo = onVideo;
        this._monitors = new Map();
        this._timer = 0;
        this._cancel = null;
    }

    _watch(parent, ...entries) {
        const key = parent.get_path();
        let watch = this._monitors.get(key);
        if (!watch) {
            const monitor = parent.monitor_directory(Gio.FileMonitorFlags.WATCH_MOVES, null);
            const paths = new Set();
            const id = monitor.connect('changed', (_m, file, other, event) => {
                if (event === Gio.FileMonitorEvent.UNMOUNTED || parent.equal(file) ||
                    paths.has(file.get_path()) || (other && paths.has(other.get_path())))
                    this._invalidate();
            });
            watch = {monitor, id, paths};
            this._monitors.set(key, watch);
        }
        for (const entry of entries)
            watch.paths.add(entry.get_path());
    }

    _clearMonitors() {
        for (const {monitor, id} of this._monitors.values()) {
            monitor.disconnect(id);
            monitor.cancel();
        }
        this._monitors.clear();
    }

    _invalidate() {
        this._cancel?.cancel();
        this._onVideo(null); // Reveal the native background immediately.
        if (this._timer)
            GLib.Source.remove(this._timer);
        this._timer = GLib.timeout_add_once(PRIORITY, 250, () => {
            this._timer = 0;
            this.start();
        });
    }

    async _checkVideo(path, cancel) {
        let file = Gio.File.new_for_path(path);
        // A chooser may return a symlink. Observe both its name and its destination.
        for (let links = 0; links <= 40; links++) {
            const parent = file.get_parent();
            if (!parent || cancel.is_cancelled())
                return false;
            // A watch inside a renamed folder cannot see that folder return
            // under its old name; keep watching the parent's entry too.
            if (parent.get_parent())
                this._watch(parent.get_parent(), parent);
            this._watch(parent, file);
            const info = await asyncIO(file, 'query_info',
                'standard::type,standard::symlink-target', NOFOLLOW, PRIORITY, cancel);
            if (info.get_file_type() !== Gio.FileType.SYMBOLIC_LINK)
                return info.get_file_type() === Gio.FileType.REGULAR;
            file = Gio.File.new_for_path(GLib.canonicalize_filename(
                info.get_symlink_target(), parent.get_path()));
        }
        return false;
    }

    async start() {
        this._clearMonitors();
        const cancel = new Gio.Cancellable();
        this._cancel = cancel;
        try {
            const dir = this._wallpaper.get_parent();
            const generated = dir.get_parent();
            const daylight = generated.get_parent();
            this._watch(daylight.get_parent(), daylight);
            await requireType(daylight, Gio.FileType.DIRECTORY, cancel);
            if (cancel.is_cancelled())
                return;
            this._watch(daylight, generated);
            await requireType(generated, Gio.FileType.DIRECTORY, cancel);
            if (cancel.is_cancelled())
                return;
            this._watch(generated, dir);
            await requireType(dir, Gio.FileType.DIRECTORY, cancel);
            if (cancel.is_cancelled())
                return;
            const manifest = dir.get_child('manifest.json');
            this._watch(dir, this._wallpaper, manifest);
            await requireType(this._wallpaper, Gio.FileType.REGULAR, cancel);
            const data = await readManifest(manifest, cancel);
            const path = data?.live_video;
            if (data?.id !== dir.get_basename() || typeof path !== 'string' ||
                path.includes('\0') || !GLib.path_is_absolute(path))
                return;
            // Typed video generations always select the extracted JPEG. An XML
            // can launch a player only for an already-applied, untagged legacy manifest.
            const poster = this._wallpaper.get_basename() === 'poster.jpg' ? this._wallpaper.get_path() : null;
            if (poster ? data.kind !== 'video' : Object.hasOwn(data, 'kind'))
                return;
            const {play_in_power_saver: playInPowerSaver = true} = data;
            if (typeof playInPowerSaver !== 'boolean')
                return;
            if (await this._checkVideo(path, cancel) && !cancel.is_cancelled())
                this._onVideo({path, poster, playInPowerSaver});
        } catch {
            // Stale, unreadable, malformed and disappearing files are all native-only.
            // A relevant setting or file event, not a polling/respawn loop, retries.
        }
    }

    destroy() {
        this._cancel?.cancel();
        this._clearMonitors();
        if (this._timer)
            GLib.Source.remove(this._timer);
        this._timer = 0;
    }
}
