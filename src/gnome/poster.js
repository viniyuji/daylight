// SPDX-License-Identifier: GPL-3.0-only
// Embedded by poster.rs. stdin is the open video; stdout is the staging JPEG.
// No filename is passed to the interpreter or parsed as a GStreamer pipeline.
function extract() {
    imports.gi.versions.Gst = '1.0';
    const {GioUnix, Gst} = imports.gi;
    Gst.init(null);

    function element(name) {
        const el = Gst.ElementFactory.make(name, null);
        if (!el)
            throw new Error(`Missing GStreamer element: ${name}`);
        return el;
    }

    const player = element('playbin');
    // Unlike fd:// (a push source), filesrc supports pull-mode seeks for
    // containers with their index at the end. Use the already-validated inode.
    player.uri = 'file:///proc/self/fd/0';
    player.flags = 1; // GST_PLAY_FLAG_VIDEO only: no audio, subtitles or visualizers
    player.video_sink = element('fakesink');
    const flip = element('videoflip');
    Gst.util_set_object_arg(flip, 'video-direction', 'auto');
    player.video_filter = flip;

    try {
        player.set_state(Gst.State.PAUSED);
        const [result, state] = player.get_state(8 * Gst.SECOND);
        if (result !== Gst.StateChangeReturn.SUCCESS || state !== Gst.State.PAUSED) {
            const message = player.get_bus().pop_filtered(Gst.MessageType.ERROR);
            if (message)
                throw new Error(`Could not decode video: ${message.parse_error()[0].message}`);
            if (result === Gst.StateChangeReturn.ASYNC)
                throw new Error('Timed out waiting for a video frame');
            throw new Error('No video frame decoded; check the file and its GStreamer decoder');
        }

        const caps = player.sample?.get_caps()?.get_structure(0);
        if (!player.n_video || !caps)
            throw new Error('The file has no decodable video stream');
        const [, width] = caps.get_int('width');
        const [, height] = caps.get_int('height');
        if (!(width > 0 && height > 0))
            throw new Error('The decoded frame has no dimensions');

        // The preroll sample is already oriented. Correct anamorphic pixels
        // and cap the long edge at 4K without stretching or cropping.
        const [hasPar, n, d] = caps.get_fraction('pixel-aspect-ratio');
        const displayWidth = width * (hasPar && n > 0 && d > 0 ? n / d : 1);
        const scale = Math.min(1, 3840 / Math.max(displayWidth, height));
        const w = Math.max(1, Math.round(displayWidth * scale));
        const h = Math.max(1, Math.round(height * scale));
        const target = Gst.Caps.from_string(
            `image/jpeg,width=(int)${w},height=(int)${h},pixel-aspect-ratio=(fraction)1/1`);
        const jpeg = player.emit('convert-sample', target)?.get_buffer();
        if (!jpeg?.get_size())
            throw new Error('Could not encode the frame as JPEG; check the GStreamer JPEG plugin');
        const bytes = jpeg.extract_dup(0, jpeg.get_size());
        const output = GioUnix.OutputStream.new(1, false);
        const [ok, written] = output.write_all(bytes, null);
        if (!ok || written !== bytes.length)
            throw new Error('Could not write the complete JPEG');
    } finally {
        player.set_state(Gst.State.NULL);
    }
}

try {
    extract();
} catch (error) {
    printerr(error.message);
    imports.system.exit(1);
}
