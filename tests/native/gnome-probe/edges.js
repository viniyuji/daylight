// SPDX-License-Identifier: GPL-3.0-only
// Only called in the private offset-monitor test. Do not pick_color(), queue
// a redraw, or paint the stage to a texture: all would hide missing damage.
import Cogl from 'gi://Cogl';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Mtk from 'gi://Mtk';
import Shell from 'gi://Shell';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

function framePixels(view, points) {
    const fb = view.get_framebuffer();
    const texture = Cogl.Texture2D.new_with_size(fb.get_context(), points.length, 1);
    const row = Cogl.Offscreen.new_with_texture(texture);
    // Copy every sample out of the SAME finished frame, before returning to
    // the compositor. The offscreen is just a packed row of copied pixels.
    points.forEach(([x, y], i) => {
        if (!fb.blit(row, x, y, i, 0, 1, 1))
            throw new Error(`Could not read the framebuffer at ${x},${y}`);
    });
    const stream = Gio.MemoryOutputStream.new_resizable();
    return new Promise((resolve, reject) => {
        Shell.Screenshot.composite_to_stream(texture, 0, 0, points.length, 1, 1,
            null, 0, 0, 1, stream, (_obj, result) => {
                try {
                    // This Shell utility reads the tiny supplied texture, not the stage.
                    const pixbuf = Shell.Screenshot.composite_to_stream_finish(result);
                    const bytes = pixbuf.get_pixels(), stride = pixbuf.get_n_channels();
                    resolve(points.map((_, i) => Array.from(bytes.subarray(i * stride, i * stride + 3))));
                } catch (error) {
                    reject(error);
                }
            });
    });
}

export async function edgeFrames() {
    if (GLib.getenv('DAYLIGHT_OBSERVE_LIVE_EDGES') !== '1')
        throw new Error('Expected the private offset-monitor test session');
    if (Main.overview.visible || Main.overview.animationInProgress ||
        !global.get_window_actors().some(a => a.meta_window.get_title() === 'Daylight Live Wallpaper'))
        return null;

    const logical = global.backend.get_monitor_manager().get_logical_monitors();
    const monitors = new Map();
    for (const view of global.stage.peek_stage_views()) {
        const layout = new Mtk.Rectangle();
        view.get_layout(layout);
        const {x, y, width: w, height: h} = layout;
        const m = Main.layoutManager.monitors.find(m =>
            m.x === x && m.y === y && m.width === w && m.height === h);
        const outputs = logical.find(l => l.get_number() === m?.index)?.get_monitors();
        if (outputs?.length !== 1 || !outputs[0].is_virtual() || view.get_scale() !== 1)
            throw new Error('Expected one unscaled private virtual output per stage view');
        const points = [
            [w / 2, h / 2], [1, h / 2],
            // The lower right scanline is below the neighboring output's
            // bottom in stage coordinates but above the bottom strip itself.
            [w - 160, 3 * h / 4], [w - 64, 3 * h / 4], [w - 1, 3 * h / 4],
            [w / 2, h - 160], [w / 2, h - 64], [w / 2, h - 1],
            [w - 1, h - 1],
        ];
        monitors.set(view, {x, y, w, h, primary: m.index === Main.layoutManager.primaryIndex,
            points, frames: []});
    }

    const pending = [], start = GLib.get_monotonic_time();
    let error = null;
    const signal = global.stage.connect('after-paint', (_stage, view) => {
        try {
            const m = monitors.get(view);
            const frame = {ms: (GLib.get_monotonic_time() - start) / 1000};
            m.frames.push(frame);
            pending.push(framePixels(view, m.points).then(pixels => {
                frame.pixels = pixels;
            }, e => { error = e; }));
        } catch (e) {
            error = e;
        }
    });
    try {
        await new Promise(resolve => GLib.timeout_add_once(GLib.PRIORITY_DEFAULT, 4000, resolve));
    } finally {
        global.stage.disconnect(signal);
    }
    await Promise.all(pending);
    if (error)
        throw error;
    return [...monitors.values()];
}
