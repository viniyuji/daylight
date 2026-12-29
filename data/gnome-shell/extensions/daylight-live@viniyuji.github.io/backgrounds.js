// SPDX-License-Identifier: GPL-3.0-only
import Clutter from 'gi://Clutter';
import GObject from 'gi://GObject';
import Meta from 'gi://Meta';
import {InjectionManager} from 'resource:///org/gnome/shell/extensions/extension.js';
import {BackgroundManager} from 'resource:///org/gnome/shell/ui/background.js';

// Isolate the native background and its video child on transparent pixels.
// Source-atop then uses Mutter's actual wallpaper alpha: the work-area bounds,
// animated corner radius and antialiasing all come from the image renderer.
const PreviewGroup = GObject.registerClass(class DaylightPreviewGroup extends Clutter.OffscreenEffect {});
const PreviewVideo = GObject.registerClass(class DaylightPreviewVideo extends Clutter.OffscreenEffect {
    vfunc_paint_target(node, context) {
        const pipeline = this.get_pipeline();
        if (pipeline !== this._pipeline) {
            pipeline.set_blend('RGBA = ADD (SRC_COLOR * (DST_COLOR[A]), DST_COLOR * (1-SRC_COLOR[A]))');
            this._pipeline = pipeline;
        }
        super.vfunc_paint_target(node, context);
    }
});

function followPreviewCorners(background, view) {
    let group = null;
    let video = null;
    const sync = () => {
        // Keep ordinary desktop mirrors on their original direct paint path.
        const rounded = background.content.rounded_clip_radius > 0;
        if (rounded === Boolean(group))
            return;
        if (rounded) {
            group = new PreviewGroup();
            video = new PreviewVideo();
            background.add_effect(group);
            view.add_effect(video);
        } else {
            view.remove_effect(video);
            background.remove_effect(group);
            group = video = null;
        }
    };
    background.content.connectObject('notify::rounded-clip-radius', sync, view);
    view.connect('destroy', () => {
        if (group)
            background.remove_effect(group);
    });
    sync();
}

// The helper supplies the whole frame. Each desktop or overview background
// clips its own centered crop, regardless of the other monitors' aspect ratios.
const CoverLayout = GObject.registerClass(class DaylightCoverLayout extends Clutter.LayoutManager {
    vfunc_get_preferred_width() {
        return [0, 0];
    }

    vfunc_get_preferred_height() {
        return [0, 0];
    }

    vfunc_allocate(container, box) {
        const clone = container.get_first_child();
        if (!clone?.source)
            return;
        const [width, height] = box.get_size();
        const [sw, sh] = clone.source.get_size();
        if (sw <= 0 || sh <= 0)
            return;

        // Mutter 50's Clone fits its source to its allocation only while
        // painting; its reported paint volume is still source-sized. Upsizing
        // the allocation leaves the bottom and right outside normal frame
        // damage. A native actor transform scales both painting and damage.
        const scale = Math.max(width / sw, height / sh);
        const x = (width - sw * scale) / 2;
        const y = (height - sh * scale) / 2;
        clone.set_scale(scale, scale); // about its default top-left pivot
        clone.allocate(new Clutter.ActorBox({x1: x, y1: y, x2: x + sw, y2: y + sh}));
    }
});

export class BackgroundMirrors {
    constructor(source, onError) {
        this._source = source;
        this._onError = onError;
        this._views = new Map();
        this._hooks = new InjectionManager();
    }

    start() {
        // Shell 50 creates, swaps and fades separate Meta.BackgroundActors for
        // the desktop, Activities workspaces and workspace-switch animations.
        // The lock dialog uses a different, non-BackgroundGroup container.
        const mirrors = this;
        this._hooks.overrideMethod(BackgroundManager.prototype, '_createBackgroundActor',
            original => function (...args) {
                const actor = original.apply(this, args);
                try {
                    mirrors._attach(actor);
                } catch (error) {
                    mirrors._onError(error);
                }
                return actor;
            });

        // Catch backgrounds created before the surface became playable. This is
        // one scene walk per start, never a polling or per-frame actor search.
        const pending = [global.stage];
        while (pending.length) {
            const actor = pending.pop();
            if (actor instanceof Meta.BackgroundActor)
                this._attach(actor);
            else if (!(actor instanceof Meta.WindowActor))
                pending.push(...actor.get_children());
        }
    }

    _attach(background) {
        if (!(background.get_parent() instanceof Meta.BackgroundGroup) ||
            this._views.has(background))
            return;

        const view = new Clutter.Actor({
            reactive: false,
            clip_to_allocation: true,
            layout_manager: new CoverLayout(),
            constraints: new Clutter.BindConstraint({
                source: background,
                coordinate: Clutter.BindCoordinate.SIZE,
            }),
        });
        view.add_child(new Clutter.Clone({
            name: 'daylight-live-wallpaper',
            reactive: false,
            source: this._source,
        }));
        this._views.set(background, view);
        view.connect('destroy', () => this._views.delete(background));
        // A child inherits background fades/visibility and has no input region.
        // Native content, right-click handling, desktop icons and windows stay put.
        background.add_child(view);
        followPreviewCorners(background, view);
    }

    destroy() {
        this._hooks.clear();
        for (const view of this._views.values())
            view.destroy();
        this._views.clear();
        this._source = null;
    }
}
