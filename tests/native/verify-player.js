// SPDX-License-Identifier: GPL-3.0-only
// python3 tests/native/session.py -- gjs -m tests/native/verify-player.js
// With no args, generate a portrait clip with four visible edges and audio.
// Or pass /absolute/video [expectedLogicalWidth expectedLogicalHeight].
import System from 'system';
import Gdk from 'gi://Gdk?version=4.0';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Graphene from 'gi://Graphene';
import Gtk from 'gi://Gtk?version=4.0';

const root = GLib.getenv('DAYLIGHT_PRIVATE_DCONF_ROOT');
if (!root || GLib.get_user_data_dir() !== `${root}/data`)
    throw new Error('Run this probe in the disposable native test session');

function check(condition, message) {
    if (!condition) {
        printerr(message);
        System.exit(1);
    }
}

const player = Gio.File.new_for_uri(import.meta.url).get_parent().resolve_relative_path(
    '../../data/gnome-shell/extensions/daylight-live@viniyuji.github.io/player.js');
const fixture = ARGV.length === 0;
const expected = ARGV.splice(1).map(Number); // Probe expectations are never arguments to player.js.
check(expected.length === 0 || (expected.length === 2 && expected.every(n => n > 0)),
    'Pass a video path and optionally its expected logical width and height');
if (fixture) {
    const gst = (...args) => Gio.Subprocess.new(['gst-launch-1.0', '-q', ...args],
        Gio.SubprocessFlags.NONE).wait_check(null);
    const audio = `${root}/player-audio.wav`;
    gst('audiotestsrc', 'num-buffers=4', '!', 'wavenc', '!', 'filesink', `location=${audio}`);
    const invalid = Gio.Subprocess.new(['timeout', '10', '/usr/bin/gjs', '-m', player.get_path(), audio],
        Gio.SubprocessFlags.STDERR_PIPE);
    const [, , error] = invalid.communicate_utf8(null, null);
    check(invalid.get_exit_status() === 1 && /no video stream/i.test(error),
        `Audio-only source did not fail cleanly before playback: ${error}`);
    print('Audio-only input rejected; the native wallpaper can remain visible');

    const video = `${root}/player-portrait.webm`;
    gst('webmmux', 'name=mux', '!', 'filesink', `location=${video}`,
        'videotestsrc', 'num-buffers=12', 'pattern=blink', '!',
        'video/x-raw,width=144,height=224,framerate=8/1', '!', 'videobox',
        'fill=green', 'top=-8', 'bottom=-8', 'left=-8', 'right=-8', '!', 'vp8enc', '!', 'mux.',
        'audiotestsrc', 'num-buffers=12', 'samplesperbuffer=1000', '!', 'audio/x-raw,rate=8000', '!',
        'vorbisenc', '!', 'mux.');
    expected.push(160, 240); // Encoded frame, including its 8-pixel border, on the 1x test display.
    ARGV.push(video);
}

// Inspect the rendered window, not the MediaFile's input texture. Each edge
// midpoint must still be green and the center must alternate black / white.
function fixtureCenter(window, view, width, height) {
    const snapshot = new Gtk.Snapshot();
    view.snapshot(snapshot, width, height);
    const bounds = new Graphene.Rect();
    bounds.init(0, 0, width, height);
    const texture = window.get_renderer().render_texture(snapshot.to_node(), bounds);
    const download = Gdk.TextureDownloader.new(texture);
    download.set_format(Gdk.MemoryFormat.R8G8B8A8);
    const [bytes, stride] = download.download_bytes();
    const pixels = bytes.get_data();
    const x = Math.floor(width / 2), y = Math.floor(height / 2);
    for (const [px, py] of [[1, y], [width - 2, y], [x, 1], [x, height - 2]]) {
        const i = py * stride + px * 4;
        check(pixels[i + 1] > pixels[i] + 60 && pixels[i + 1] > pixels[i + 2] + 60 &&
            pixels[i + 3] === 255, `Cropped or padded source edge at ${px},${py}`);
    }
    return pixels[y * stride + x * 4] > 128;
}

Gdk.set_allowed_backends('wayland');
Gtk.init();
const windows = Gtk.Window.get_toplevels();
const startup = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 10, () =>
    check(false, 'The helper never mapped'));

windows.connect('items-changed', (list, first, _removed, added) => {
    check(list.get_n_items() <= 1, 'The helper created more than one window');
    for (let i = first; i < first + added; i++) {
        const window = list.get_item(i);
        window.connect('map', () => {
            GLib.Source.remove(startup);
            const picture = window.child;
            const stream = picture.paintable;
            const image = stream.get_current_image();
            check(window.title === 'Daylight Live Wallpaper' && !window.decorated &&
                !window.resizable, 'Wrong window');
            check(!window.can_focus && !window.can_target && !picture.can_target, 'Interactive window');
            check(picture.content_fit === Gtk.ContentFit.FILL, 'Source may be cropped or letterboxed');
            check(image instanceof Gdk.Texture && stream.has_video, 'Mapped before a decoded frame');
            check(!fixture || stream.has_audio, 'The mute fixture must have an audible track');
            check(stream.muted && stream.volume === 0, 'Unmuted at first map');
            print(`First map: ${image.get_width()}×${image.get_height()} texture, muted`);

            const view = fixture && Gtk.WidgetPaintable.new(window);
            const duration = stream.duration;
            check(duration > 0, 'This loop probe needs a clip with known duration');
            GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, Math.ceil(2 * duration / 1e6) + 10, () =>
                check(false, 'Timed out waiting for two loops with new frames'));
            let previous = 0;
            let previousImage = image;
            let loops = 0;
            let frames = 0;
            const loopWatch = stream.connect('notify::timestamp', () => {
                const position = stream.timestamp;
                const current = stream.get_current_image();
                if (previous - position > duration / 2) {
                    loops++;
                    frames = 0;
                } else if (loops && current instanceof Gdk.Texture && current !== previousImage)
                    frames++;
                previous = position;
                previousImage = current;
                if (loops < 2 || frames < 2)
                    return;
                stream.disconnect(loopWatch);
                const surface = window.get_surface();
                const width = surface.get_width(), height = surface.get_height();
                check(width > 0 && height > 0 && width === picture.get_width() &&
                    height === picture.get_height(), 'The picture does not fill the Wayland surface');
                check(width <= (stream.get_intrinsic_width() || image.get_width()) &&
                    height <= (stream.get_intrinsic_height() || image.get_height()) &&
                    Math.max(width, height) <= 1920, `Unbounded or upscaled source: ${width}×${height}`);
                if (expected.length)
                    check(width === expected[0] && height === expected[1],
                        `Expected ${expected.join('×')} logical pixels, got ${width}×${height}`);
                const aspect = stream.get_intrinsic_aspect_ratio() || image.get_intrinsic_aspect_ratio();
                check(Math.abs(width - height * aspect) <= Math.max(1, aspect) + 1e-5,
                    `Surface ${width}×${height} does not preserve display aspect ${aspect}`);
                check(stream.muted && stream.volume === 0, 'Unmuted after looping');
                print(`Two real loops with fresh frames at ${width}×${height}, still muted`);
                if (!fixture)
                    System.exit(0);
                // Sample independently: a periodic stream timestamp could
                // always coincide with the same phase of the blinking center.
                const centerValues = new Set();
                GLib.timeout_add(GLib.PRIORITY_DEFAULT, 73, () => {
                    centerValues.add(fixtureCenter(window, view, width, height));
                    if (centerValues.size < 2)
                        return GLib.SOURCE_CONTINUE;
                    print('Four uncropped source edges and a changing center reached the window');
                    System.exit(0);
                });
            });
        });
    }
});

// Observe the actual helper without a test-only API or modifying its clock.
await import(player.get_uri());
