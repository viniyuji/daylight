import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import {Extension, InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import {LiveProbe} from './live.js';

// Test-only observation of the compositor calls, after they have run.
export default class PlaybackProbe extends Extension {
    enable() {
        const root = GLib.getenv('DAYLIGHT_PRIVATE_DCONF_ROOT');
        if (!root || GLib.get_user_data_dir() !== `${root}/data`)
            throw new Error('The playback probe only runs in the disposable test session');

        if (GLib.getenv('DAYLIGHT_OBSERVE_LIVE') === '1')
            this._live = new LiveProbe();
        if (GLib.getenv('DAYLIGHT_OBSERVE_PLAYBACK') !== '1')
            return;

        const trace = Gio.File.new_for_path(`${root}/playback.jsonl`);
        const owned = `${root}/managed data & #/assets/`;
        let last = null;
        const record = (from, to, alpha) => {
            const first = from?.get_path();
            const second = to?.get_path() ?? null;
            if (!first?.startsWith(owned) || (second && !second.startsWith(owned)))
                return;
            const cache = Meta.BackgroundImageCache.get_default();
            const loaded = cache.load(from).is_loaded() && (!to || cache.load(to).is_loaded());
            const key = `${first}:${second}:${loaded}`;
            if (last === key)
                return;
            last = key;
            const event = {first, second, loaded, alpha, at: Date.now()};
            const stream = trace.append_to(Gio.FileCreateFlags.NONE, null);
            try {
                stream.write_all(new TextEncoder().encode(`${JSON.stringify(event)}\n`), null);
            } finally {
                stream.close(null);
            }
        };
        this._hooks = new InjectionManager();
        this._hooks.overrideMethod(Meta.Background.prototype, 'set_file', original => function (file, style) {
            const result = original.call(this, file, style);
            record(file, null, null);
            return result;
        });
        this._hooks.overrideMethod(Meta.Background.prototype, 'set_blend', original => function (from, to, alpha, style) {
            const result = original.call(this, from, to, alpha, style);
            if (alpha >= 0.2 && alpha <= 0.8)
                record(from, to, alpha);
            return result;
        });
        GLib.file_set_contents(trace.get_path(), '');
    }

    disable() {
        this._live?.destroy();
        this._live = null;
        this._hooks?.clear();
        this._hooks = null;
    }
}
