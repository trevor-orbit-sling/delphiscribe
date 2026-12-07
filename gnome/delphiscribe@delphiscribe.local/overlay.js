import Cairo from 'cairo';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {
    EMBERS_MAX_HEIGHT, OVERLAY_PALETTES, OVERLAY_STYLES, PILLS_HEIGHT, PILLS_WIDTH, RecordingWave,
    WAVE_BASELINE, WAVE_HEIGHT, customPalette, gapFeather, halfPerimeter, roundedOutline, setInk,
} from './wave.js';

const PADDING = 12;
const RIM_INSET = 1.5;
const INSET = PADDING + RIM_INSET;
// Pulse strips straddle the rim so its light can spill both ways.
const PULSE_BAND = 16;
const DEFAULT_PALETTE = OVERLAY_PALETTES.get('ice');
const GAP_STYLES = new Set(['wave', 'silk']);

function readStyle(preferences) {
    const style = preferences?.overlay_style;
    if (OVERLAY_STYLES.includes(style))
        return style;
    // Older settings had a single glow toggle; embers replaced it.
    return style === undefined && preferences?.overlay_particles === true ? 'embers' : 'wave';
}

function readPalette(preferences) {
    if (preferences?.overlay_color === 'custom')
        return customPalette(preferences.overlay_custom_color) ?? DEFAULT_PALETTE;
    return OVERLAY_PALETTES.get(preferences?.overlay_color) ?? DEFAULT_PALETTE;
}

export class Overlay {
    constructor() {
        this._pulse = ['top', 'right', 'bottom', 'left'].map(edge => {
            const actor = this._actor(`delphiscribe-pulse-${edge}`);
            const strip = {actor, x: 0, y: 0};
            actor.connect('repaint', () => this._paintPulse(strip));
            return strip;
        });
        this._style = 'wave';
        this._gap = 0;
        this._frame = this._actor('delphiscribe-rim');
        this._trace = this._actor('delphiscribe-wave');
        this._caption = new St.Label({
            name: 'delphiscribe-transcript', reactive: false, can_focus: false, visible: false,
            style: 'background-color: #10232d; color: #f2f4ee; border-radius: 8px; padding: 5px 10px; font-size: 12px;',
        });
        this._caption.clutter_text.set_single_line_mode(true);
        Main.layoutManager.addChrome(this._caption, {trackFullscreen: false});
        this._feedback = true;
        this._wave = new RecordingWave();
        this._palette = DEFAULT_PALETTE;
        this._tint = null;
        const xdgConfig = GLib.getenv('XDG_CONFIG_HOME');
        const config = xdgConfig && GLib.path_is_absolute(xdgConfig)
            ? xdgConfig : GLib.build_filenamev([GLib.get_home_dir(), '.config']);
        this._preferences = Gio.File.new_for_path(GLib.build_filenamev([config, 'delphiscribe', 'settings.json']));
        this._settings = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'});
        this._timeline = new Clutter.Timeline({
            actor: this._frame, duration: 1000, repeat_count: -1,
        });
        this._timeline.connect('new-frame', () => {
            const moving = this._wave.tick(GLib.get_monotonic_time() / 1e6);
            if (this._trace.visible)
                this._trace.queue_repaint();
            for (const {actor} of this._pulse) {
                if (actor.visible)
                    actor.queue_repaint();
            }
            if (!moving)
                this._timeline.stop();
        });
        this._frame.connect('repaint', () => this._paintFrame());
        this._trace.connect('repaint', () => this._paintTrace());
        this._signals = [
            [this._settings, this._settings.connect('changed::enable-animations', () => this._layout())],
            [Main.layoutManager, Main.layoutManager.connect('monitors-changed', () => this._layout())],
        ];
        this._windowSignals = [];
        this._window = null;
        this._phase = 'idle';
        this._loadAppearance();
    }

    _ink() {
        return this._tint ?? this._palette;
    }

    _actor(name) {
        const actor = new St.DrawingArea({name, reactive: false, can_focus: false, visible: false});
        Main.layoutManager.addChrome(actor, {trackFullscreen: false});
        return actor;
    }

    /**
     * Show the outline for `window`. `tint` names a palette that overrides the
     * user's colour, such as amber while editing, until the overlay hides.
     */
    show(window, phase, {tint = null} = {}) {
        if (window !== this._window) {
            this.hide();
            this._window = window;
            this._windowSignals = ['position-changed', 'size-changed']
                .map(signal => window.connect(signal, () => this._layout()));
        }
        const ink = tint ? OVERLAY_PALETTES.get(tint) ?? null : null;
        if (ink !== this._tint) {
            this._tint = ink;
            this._frame.queue_repaint();
            this._trace.queue_repaint();
        }
        if (phase === 'recording' && this._phase !== 'recording')
            this._loadAppearance();
        this._phase = phase;
        if (phase !== 'recording')
            this.clearTranscript();
        this._layout();
    }

    _loadAppearance() {
        this._appearanceLoad?.cancel();
        const request = new Gio.Cancellable();
        this._appearanceLoad = request;
        this._preferences.load_contents_async(request, (file, result) => {
            if (request !== this._appearanceLoad)
                return;
            this._appearanceLoad = null;
            let preferences;
            try {
                const [, bytes] = file.load_contents_finish(result);
                preferences = JSON.parse(new TextDecoder().decode(bytes));
            } catch (error) {
                if (!error.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.NOT_FOUND))
                    return;
            }
            this._palette = readPalette(preferences);
            this._frame.queue_repaint();
            const style = readStyle(preferences);
            if (this._style !== style) {
                this._style = style;
                this._wave.reset();
                this._wave.style = style;
                this._layout();
            }
            this._feedback = preferences?.live_feedback !== false;
            if (!this._feedback)
                this.clearTranscript();
            this._trace.queue_repaint();
        });
    }

    levels(levels) {
        if ((!this._trace.visible && !this._pulse[0].actor.visible) || levels.length !== 6)
            return;
        const volume = Math.max(...levels);
        this._frame.opacity = Math.round(192 + 63 * volume);
        this._trace.opacity = this._frame.opacity;
        if (this._wave.setAudio(levels, volume) && !this._timeline.is_playing())
            this._timeline.start();
    }

    hide() {
        for (const signal of this._windowSignals)
            this._window.disconnect(signal);
        this._windowSignals = [];
        this._window = null;
        this._phase = 'idle';
        this._tint = null;
        this._frame.hide();
        this.clearTranscript();
        this._stopMotion();
    }

    destroy() {
        this.hide();
        this._appearanceLoad?.cancel();
        this._appearanceLoad = null;
        for (const [object, signal] of this._signals)
            object.disconnect(signal);
        for (const {actor} of this._pulse)
            actor.destroy();
        this._trace.destroy();
        this._caption.destroy();
        this._frame.destroy();
    }

    _stopMotion() {
        this._timeline.stop();
        this._wave.reset();
        this._hideTrace();
        this._hidePulse();
    }

    _hideTrace() {
        this._trace.hide();
        this._setGap(0);
    }

    _hidePulse() {
        for (const {actor} of this._pulse)
            actor.hide();
    }

    _setGap(width) {
        if (this._gap !== width) {
            this._gap = width;
            this._frame.queue_repaint();
        }
    }

    _layout() {
        if (!this._window)
            return;
        const rect = this._window.get_frame_rect();
        if (rect.width < 12 || rect.height < 12) {
            this._frame.hide();
            this._caption.hide();
            this._stopMotion();
            return;
        }
        const monitorIndex = this._window.get_monitor();
        const monitor = monitorIndex < 0 ? null : global.display.get_monitor_geometry(monitorIndex);
        const expanded = this._window.is_fullscreen() ||
            (monitor && (rect.width >= monitor.width - 2 || rect.height >= monitor.height - 2));
        const radius = expanded ? 3 : 11;
        const wasRadius = this._radius;
        this._radius = radius;
        this._frame.set_position(rect.x - PADDING, rect.y - PADDING);
        this._frame.set_size(rect.width + 2 * PADDING, rect.height + 2 * PADDING);
        this._frame.opacity = this._phase === 'recording' ? 224 : 152;
        this._frame.show();
        if (wasRadius !== radius)
            this._frame.queue_repaint();
        this._layoutCaption(rect);

        if (this._phase !== 'recording' || !this._settings.get_boolean('enable-animations')) {
            this._stopMotion();
            return;
        }
        if (this._style === 'pulse') {
            this._hideTrace();
            if (!this._layoutPulse(rect))
                this._stopMotion();
            return;
        }
        this._hidePulse();
        const placement = this._tracePlacement(rect);
        if (!placement) {
            this._stopMotion();
            return;
        }
        const [x, y, width, height] = placement;
        const resized = this._trace.width !== width || this._trace.height !== height;
        this._trace.set_position(rect.x + x, rect.y + y);
        this._trace.set_size(width, height);
        this._trace.opacity = this._frame.opacity;
        this._trace.show();
        if (resized)
            this._trace.queue_repaint();
        this._setGap(GAP_STYLES.has(this._style) ? width : 0);
    }

    /** Where the trace actor sits for the current style, relative to the window. */
    _tracePlacement(rect) {
        const inset = Math.ceil(RIM_INSET);
        switch (this._style) {
        case 'embers': {
            const height = Math.min(EMBERS_MAX_HEIGHT, Math.floor(rect.height * 0.45));
            if (rect.width < 48 || height < 24)
                return null;
            return [inset, rect.height - inset - height, rect.width - 2 * inset, height];
        }
        case 'pills':
            if (rect.width < PILLS_WIDTH + 24 || rect.height < 90)
                return null;
            return [(rect.width - PILLS_WIDTH) / 2, rect.height - 22 - PILLS_HEIGHT / 2,
                PILLS_WIDTH, PILLS_HEIGHT];
        default: {
            const width = Math.min(320, rect.width - 42);
            if (width < 48)
                return null;
            return [(rect.width - width) / 2, rect.height - RIM_INSET - WAVE_BASELINE, width, WAVE_HEIGHT];
        }
        }
    }

    _layoutPulse(rect) {
        const {width, height} = rect;
        const band = PULSE_BAND;
        if (width < 4 * band || height < 4 * band)
            return false;
        this._pulseOutline = [RIM_INSET, RIM_INSET, width - RIM_INSET, height - RIM_INSET, this._radius];
        this._wave.pulseLength = halfPerimeter(this._pulseOutline);
        // Four strips keep the transparent centre out of the Cairo surfaces.
        const layouts = [
            [-band, -band, width + 2 * band, 2 * band],
            [width - band, band, 2 * band, height - 2 * band],
            [-band, height - band, width + 2 * band, 2 * band],
            [-band, band, 2 * band, height - 2 * band],
        ];
        for (const [index, strip] of this._pulse.entries()) {
            const [x, y, stripWidth, stripHeight] = layouts[index];
            Object.assign(strip, {x, y});
            strip.actor.set_position(rect.x + x, rect.y + y);
            strip.actor.set_size(stripWidth, stripHeight);
            strip.actor.show();
            strip.actor.queue_repaint();
        }
        return true;
    }

    transcript(text) {
        if (!this._feedback || !this._window || this._phase !== 'recording')
            return;
        const message = [...text.trim().replace(/\s+/gu, ' ')];
        if (!message.length)
            return;
        this._caption.text = (message.length > 72 ? '…' : '') + message.slice(-72).join('');
        this._layoutCaption(this._window.get_frame_rect());
    }

    clearTranscript() {
        this._caption.hide();
        this._caption.text = '';
    }

    _layoutCaption(rect) {
        if (!this._caption.text || rect.width < 130 || rect.height < 90) {
            this._caption.hide();
            return;
        }
        const [, naturalWidth] = this._caption.get_preferred_width(-1);
        const width = Math.min(naturalWidth, 420, rect.width - 36);
        const [, height] = this._caption.get_preferred_height(width);
        this._caption.set_size(width, height);
        this._caption.set_position(rect.x + (rect.width - width) / 2, rect.y + rect.height - height - 28);
        this._caption.show();
    }

    _paintTrace() {
        const [width, height] = this._trace.get_surface_size();
        const canvas = this._trace.get_context();
        const frameWidth = this._frame.width;
        const gradientLeft = INSET - (frameWidth - width) / 2;
        const gradientWidth = frameWidth - 2 * INSET;
        switch (this._style) {
        case 'silk':
            this._wave.drawSilk(canvas, width, WAVE_BASELINE, this._ink(), gradientLeft, gradientWidth);
            break;
        case 'embers':
            this._wave.drawEmbers(canvas, width, height, this._ink(), this._radius);
            break;
        case 'pills':
            this._wave.drawPills(canvas, width, height, this._ink());
            break;
        default:
            this._wave.draw(canvas, width, WAVE_BASELINE, this._ink(), gradientLeft, gradientWidth);
        }
        canvas.$dispose();
    }

    _paintPulse({actor, x, y}) {
        if (!this._pulseOutline)
            return;
        const canvas = actor.get_context();
        canvas.translate(-x, -y);
        this._wave.drawPulse(canvas, this._pulseOutline, this._ink());
        canvas.$dispose();
    }

    _paintFrame() {
        const [width, height] = this._frame.get_surface_size();
        const inset = INSET;
        const right = width - inset;
        const bottom = height - inset;
        if (right <= inset || bottom <= inset)
            return;
        const canvas = this._frame.get_context();
        const inkWidth = right - inset;
        const outline = () => roundedOutline(canvas, inset, inset, right, bottom, this._radius);
        outline();
        for (let spread = 20; spread >= 4; spread -= 2) {
            setInk(canvas, this._ink().rimGlow, spread >= 14 ? 0.03 : 0.06, inset, inkWidth);
            canvas.setLineWidth(spread);
            canvas.strokePreserve();
        }
        canvas.newPath();
        // Draw the rim on its own layer so it can fade out where the trace takes over.
        canvas.pushGroup();
        outline();
        setInk(canvas, this._ink().rim, 1, inset, inkWidth);
        canvas.setLineWidth(2);
        canvas.stroke();
        if (this._gap) {
            const trace = this._gap;
            const left = (width - trace) / 2;
            const feather = gapFeather(trace) / trace;
            const fade = new Cairo.LinearGradient(left, 0, left + trace, 0);
            for (const [stop, alpha] of [[0, 0], [feather, 1], [1 - feather, 1], [1, 0]])
                fade.addColorStopRGBA(stop, 0, 0, 0, alpha);
            canvas.setOperator(Cairo.Operator.DEST_OUT);
            canvas.setSource(fade);
            canvas.rectangle(left, bottom - 3, trace, 6);
            canvas.fill();
            canvas.setOperator(Cairo.Operator.OVER);
        }
        canvas.popGroupToSource();
        canvas.paint();
        canvas.$dispose();
    }
}
