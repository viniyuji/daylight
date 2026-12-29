// SPDX-License-Identifier: GPL-3.0-only
import Clutter from 'gi://Clutter';
import Shell from 'gi://Shell';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

// Black then white, preserving the target's alpha. The difference at a stage
// pixel measures *this actor's* coverage independently of the movie, poster
// and Shell theme. Nothing else on the stage gets the effect.
async function measureCoverage(actor, samples, field) {
    const marker = new Clutter.BrightnessContrastEffect();
    const shooter = new Shell.Screenshot();
    actor.add_effect(marker);
    try {
        for (const sample of samples) {
            marker.set_brightness(-1);
            const [black] = await shooter.pick_color(sample.x, sample.y);
            marker.set_brightness(1);
            const [white] = await shooter.pick_color(sample.x, sample.y);
            sample[field] = white.red - black.red;
        }
    } finally {
        actor.remove_effect(marker);
    }
}

export async function checkWorkspaceCorners(players) {
    if (!Main.overview.visible || Main.overview.animationInProgress)
        throw new Error('Expected the settled private Activities overview');
    const display = Main.overview._overview.controls._workspacesDisplay;
    const card = display._getPrimaryView().getActiveWorkspace()._background;
    const background = card._bgManager.backgroundActor;
    const radius = background.content.rounded_clip_radius;
    if (!background.mapped || !background.has_allocation() || !(radius > 0))
        throw new Error(`Expected a visible, natively rounded workspace card; radius=${radius}`);

    const pending = background.get_children();
    let mirror;
    while (pending.length) {
        const child = pending.pop();
        if (child instanceof Clutter.Clone && players.includes(child.source)) {
            mirror = child;
            break;
        }
        pending.push(...child.get_children());
    }
    if (!mirror?.mapped)
        throw new Error('The active workspace card has no mapped live video clone');

    // Shell rounds the work area, not the full monitor texture (notably the
    // top panel). Project the work-area corners and native radius to the stage.
    const monitor = Main.layoutManager.monitors[background.monitor];
    const area = Main.layoutManager.getWorkAreaForMonitor(background.monitor);
    const [originX, originY] = background.get_transformed_position();
    const [width, height] = background.get_transformed_size();
    const samples = [];
    for (const [left, top] of [[true, true], [false, true], [true, false], [false, false]]) {
        const corner = `${top ? 'top' : 'bottom'}-${left ? 'left' : 'right'}`;
        // Both points lie inside the rectangle, on opposite sides of its arc.
        for (const inside of [false, true]) {
            const inset = radius * (inside ? 0.45 : 0.15);
            const u = area.x - monitor.x + (left ? inset : area.width - inset);
            const v = area.y - monitor.y + (top ? inset : area.height - inset);
            samples.push({
                corner, inside,
                x: Math.floor(originX + width * u / monitor.width),
                y: Math.floor(originY + height * v / monitor.height),
            });
        }
    }

    // Same actor, coordinates, radius and layout for the native reference and
    // live measurement. Opacity leaves the real clone allocated throughout.
    const opacity = mirror.opacity;
    try {
        mirror.opacity = 0;
        await measureCoverage(background, samples, 'native');
    } finally {
        mirror.opacity = opacity;
    }
    await measureCoverage(mirror, samples, 'live');
    for (const {corner, inside, x, y, native, live} of samples) {
        const detail = `${inside ? 'inside' : 'outside'} ${corner} arc at (${x}, ${y}), radius ${radius}: ` +
            `native coverage=${native}/255, video coverage=${live}/255`;
        // A hidden card or misplaced sample cannot serve as the reference.
        if (!(inside ? native >= 224 : Math.abs(native) <= 5))
            throw new Error(`Unexpected native card: ${detail}`);
        if (!(Math.abs(live - native) <= 8))
            throw new Error(`Live video does not follow the workspace corner: ${detail}`);
    }
}
