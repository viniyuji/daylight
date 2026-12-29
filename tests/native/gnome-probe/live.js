// Test-only, exported on the disposable Shell's existing session bus. Sample
// paints scene colors for the mode/crop checks; EdgeFrames observes natural
// output updates and must never call pick_color() to force a fresh paint.
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {checkWorkspaceCorners} from './corners.js';
import {edgeFrames} from './edges.js';

const IFACE = `<node><interface name="io.github.viniyuji.Daylight.Test">
    <method name="Sample"><arg direction="out" type="s"/></method>
    <method name="EdgeFrames"><arg direction="out" type="s"/></method>
    <method name="CheckWorkspaceCorners"/>
    <method name="SetLockMode"><arg direction="in" type="b"/></method>
</interface></node>`;

// Interior desktop points also reach the workspace cards in Activities.
// Include off-center points so stretching and off-center cropping are visible.
const POINTS = [[0.05, 0.5], [0.15, 0.22], [0.35, 0.4], [0.5, 0.52], [0.65, 0.6], [0.85, 0.78], [0.95, 0.5]];
const isPlayer = win => win?.get_title() === 'Daylight Live Wallpaper';
const rect = a => [...a.get_transformed_position(), ...a.get_transformed_size()];

function mirrors(players) {
    const backgrounds = new Map();
    const layers = [];
    const pending = [global.stage];
    while (pending.length) {
        const actor = pending.pop();
        if (actor instanceof Meta.BackgroundActor && actor.get_parent() instanceof Meta.BackgroundGroup)
            backgrounds.set(actor, 0);
        if (actor.name === 'daylight-live-wallpaper' ||
            (actor instanceof Clutter.Clone && players.includes(actor.source))) {
            let parent = actor.get_parent();
            let reactive = actor.reactive;
            while (parent && !(parent instanceof Meta.BackgroundActor)) {
                reactive ||= parent.reactive;
                parent = parent.get_parent();
            }
            if (backgrounds.has(parent))
                backgrounds.set(parent, backgrounds.get(parent) + 1);
            // Use transformed rectangles: this measures the painted crop even
            // if the renderer uses transforms instead of actor allocation.
            const allocated = actor.mapped && actor.has_allocation() && parent?.has_allocation();
            const [hasPaintBox, box] = allocated ? actor.get_paint_box() : [false, null];
            layers.push({
                monitor: backgrounds.has(parent) ? parent.monitor : -1,
                sameSource: players.length === 1 && actor.source === players[0],
                reactive,
                view: allocated ? rect(parent) : null,
                frame: allocated ? rect(actor) : null,
                paintBox: hasPaintBox ? [box.x1, box.y1, box.x2, box.y2] : null,
            });
        }
        pending.push(...actor.get_children());
    }
    return {layers, copies: [...backgrounds.values()]};
}

export class LiveProbe {
    constructor() {
        this._object = Gio.DBusExportedObject.wrapJSObject(IFACE, this);
        this._object.export(Gio.DBus.session, '/io/github/viniyuji/Daylight/Test');
    }

    destroy() {
        this._object.unexport();
    }

    SetLockMode(locked) {
        // Exercise Shell's actual lock-session transition, without a display manager
        // or PAM and without requesting a system lock. This probe is private-only.
        if (locked && !Main.sessionMode.isLocked)
            Main.sessionMode.pushMode('unlock-dialog');
        else if (!locked && Main.sessionMode.currentMode === 'unlock-dialog')
            Main.sessionMode.popMode('unlock-dialog');
    }

    async EdgeFramesAsync(_args, invocation) {
        try {
            invocation.return_value(new GLib.Variant('(s)', [JSON.stringify(await edgeFrames())]));
        } catch (e) {
            invocation.return_dbus_error('io.github.viniyuji.Daylight.Test.Error', String(e));
        }
    }

    async CheckWorkspaceCornersAsync(_args, invocation) {
        try {
            const players = global.get_window_actors().filter(a => isPlayer(a.meta_window));
            await checkWorkspaceCorners(players);
            invocation.return_value(null);
        } catch (e) {
            invocation.return_dbus_error('io.github.viniyuji.Daylight.Test.Error', String(e));
        }
    }

    async SampleAsync(_args, invocation) {
        try {
            const shooter = new Shell.Screenshot();
            const locked = Main.sessionMode.isLocked;
            const players = global.get_window_actors().filter(a => isPlayer(a.meta_window));
            const logical = global.backend.get_monitor_manager().get_logical_monitors();
            const monitors = {};
            let picked = false;
            for (const m of Main.layoutManager.monitors) {
                const outputs = logical.find(l => l.get_number() === m.index).get_monitors();
                if (outputs.length !== 1 || !outputs[0].is_virtual())
                    throw new Error('Expected only the private Shell’s separate virtual outputs');
                const pixels = [];
                if (!locked) {
                    for (const [u, v] of POINTS) {
                        const x = m.x + Math.floor(m.width * u);
                        const y = m.y + Math.floor(m.height * v);
                        const hit = global.stage.get_actor_at_pos(Clutter.PickMode.REACTIVE, x, y);
                        picked ||= !!hit && players.some(a => a === hit || a.contains(hit));
                        const [p] = await shooter.pick_color(x, y);
                        pixels.push([p.red, p.green, p.blue]);
                    }
                }
                monitors[outputs[0].get_connector()] = {
                    index: m.index, primary: m.index === Main.layoutManager.primaryIndex,
                    width: m.width, height: m.height, pixels,
                };
            }
            const data = {
                monitors, points: POINTS, ...mirrors(players),
                players: players.map(a => ({
                    id: a.meta_window.get_stable_sequence(), pid: a.meta_window.get_pid(),
                    size: a.get_size(), skipTaskbar: a.meta_window.is_skip_taskbar(),
                })),
                inSwitcher: global.display.get_tab_list(Meta.TabList.NORMAL_ALL, null).some(isPlayer),
                focused: isPlayer(global.display.focus_window),
                picked,
                overview: Main.overview.visible,
                animating: Main.overview.animationInProgress,
                locked,
            };
            invocation.return_value(new GLib.Variant('(s)', [JSON.stringify(data)]));
        } catch (e) {
            invocation.return_dbus_error('io.github.viniyuji.Daylight.Test.Error', String(e));
        }
    }
}
