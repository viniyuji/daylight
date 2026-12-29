// SPDX-License-Identifier: GPL-3.0-only
// Standalone GJS process. Shell owns positioning, stacking and its lifetime.
import Cairo from 'cairo';
import System from 'system';
import Gdk from 'gi://Gdk?version=4.0';
import GdkPixbuf from 'gi://GdkPixbuf?version=2.0';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Gtk from 'gi://Gtk?version=4.0';

const TITLE = 'Daylight Live Wallpaper';
const MAX_SURFACE_EDGE = 1920; // backing pixels, not monitor coordinates

function fail(message) {
    // This dedicated process has nothing to recover. Synchronously clearing a
    // failed/prerolling pipeline can block waiting for its streaming thread.
    printerr(`Daylight Live: ${message}`);
    System.exit(1);
}

function posterSize(poster, input) {
    if (!poster)
        return null;
    try {
        // Apply already resolved the video's pixel aspect when creating this
        // JPEG. GTK's GStreamer paintable can report coded pixels instead.
        // Read only the header, never decode a second video for dimensions.
        const times = 'time::modified,time::modified-usec';
        const sourceTime = input.query_info(times, null).get_modification_date_time();
        const posterTime = Gio.File.new_for_path(poster)
            .query_info(times, Gio.FileQueryInfoFlags.NONE, null).get_modification_date_time();
        if (sourceTime && posterTime && sourceTime.compare(posterTime) > 0)
            return null; // The source changed after Apply; its old poster may no longer fit.
        const [format, width, height] = GdkPixbuf.Pixbuf.get_file_info(poster);
        return format && width > 0 && height > 0 ? [width, height] : null;
    } catch {
        return null;
    }
}

function surfaceSize(media, frame, poster) {
    const [width, height] = poster ?? [media.get_intrinsic_width() || frame.get_width(),
        media.get_intrinsic_height() || frame.get_height()];
    const ratio = poster ? width / height : media.get_intrinsic_aspect_ratio();
    const aspect = Number.isFinite(ratio) && ratio > 0 ? ratio : width / height;
    const displayHeight = Math.min(height, width / aspect);
    const displayWidth = displayHeight * aspect;

    // Fit within the natural dimensions and budget the backing buffer for the
    // densest current output, including fractional scales. Choose this once:
    // refitting clones after a layout change never resizes or reopens the video.
    let density = 1;
    for (const monitor of Gdk.Display.get_default().get_monitors())
        density = Math.max(density, monitor.get_scale?.() ?? monitor.get_scale_factor());
    const scale = Math.min(1, MAX_SURFACE_EDGE / Math.max(displayWidth, displayHeight)) / density;
    return [Math.max(1, Math.round(displayWidth * scale)), Math.max(1, Math.round(displayHeight * scale))];
}

function play(args) {
    // An already-loaded v1/v2 Shell extension still passes monitor dimensions
    // until the next login. Accept its call, but never crop the source here.
    const oldCall = args.length === 3 && args.slice(1).every(n => /^[1-9]\d*$/.test(n));
    const hasPoster = args.length === 2 && GLib.path_is_absolute(args[1]);
    if (args.length !== 1 && !oldCall && !hasPoster)
        throw new Error('Usage: player.js /absolute/local/video [/absolute/managed/poster.jpg]');
    const [path] = args;
    if (!GLib.path_is_absolute(path) || !GLib.file_test(path, GLib.FileTest.IS_REGULAR))
        throw new Error(`Not an absolute path to a regular file: ${path}`);

    // Keep an open, seekable file for every loop. Report I/O failures here:
    // GTK's URI source can otherwise receive a null stream on its worker.
    const input = Gio.File.new_for_path(path).read(null);
    const header = input.read_bytes(4096, null);
    if (!header.get_size())
        throw new Error('The video file is empty');
    // GStreamer can present a standalone JPEG as a looping one-frame video.
    // Check the bytes, not the suffix; let GStreamer decide unknown types.
    const [type] = Gio.content_type_guess(null, header.get_data());
    if (Gio.content_type_get_mime_type(type)?.startsWith('image/'))
        throw new Error('Expected a video file, not an image');
    input.seek(0, GLib.SeekType.SET, null);
    const geometry = posterSize(hasPoster ? args[1] : null, input);

    Gdk.set_allowed_backends('wayland');
    Gtk.init();
    // GTK 4.22 configures GStreamer's looping when it opens the file. Audio
    // settings, conversely, must target the newly created (paused) player.
    const media = Gtk.MediaFile.new();
    media.set_loop(true);
    media.set_input_stream(input);
    const openError = media.get_error();
    if (openError)
        throw openError;
    media.set_muted(true);
    media.set_volume(0);
    const picture = new Gtk.Picture({
        paintable: media,
        // The surface already has the display aspect (rounded to logical
        // pixels). Give Shell all the pixels; each clone does its own crop.
        content_fit: Gtk.ContentFit.FILL,
        can_shrink: true,
        can_target: false,
    });
    const window = new Gtk.Window({
        title: TITLE,
        decorated: false,
        deletable: false,
        resizable: false,
        can_focus: false,
        can_target: false,
        child: picture,
    });
    window.connect('realize', () => window.get_surface().set_input_region(new Cairo.Region()));

    media.connect('notify::error', () => {
        const error = media.get_error();
        if (error)
            fail(error.message);
    });
    media.connect('notify::ended', () => {
        if (media.get_ended())
            fail('Video ended without looping');
    });
    // Check preroll on GTK's main context. A sink can invalidate its paintable
    // from a streaming thread, where it is not safe to enter GJS. This source
    // is removed after startup; normal frame delivery stays entirely native.
    let deadline = GLib.get_monotonic_time() + 6 * GLib.USEC_PER_SEC;
    GLib.timeout_add(GLib.PRIORITY_DEFAULT, 25, () => {
        const now = GLib.get_monotonic_time();
        const prepared = media.is_prepared();
        const frame = prepared && media.get_current_image();
        if (prepared && !media.has_video) {
            fail('The file has no video stream');
        } else if (frame instanceof Gdk.Texture) {
            const [width, height] = surfaceSize(media, frame, geometry);
            // A default alone would be clamped to Mutter's work area, which
            // would distort large or portrait sources on a smaller monitor.
            window.set_size_request(width, height);
            window.set_default_size(width, height);
            window.set_visible(true); // Do not request activation/focus.
            media.play();
        } else if (now >= deadline) {
            fail('No video frame decoded; check the file and its GStreamer decoder');
        } else {
            // Metadata can say "has video" even if only audio could preroll.
            if (prepared)
                deadline = Math.min(deadline, now + 1.5 * GLib.USEC_PER_SEC);
            return GLib.SOURCE_CONTINUE;
        }
        return GLib.SOURCE_REMOVE;
    });
    new GLib.MainLoop(null, false).run();
}

try {
    play(ARGV);
} catch (error) {
    fail(error.message);
}
