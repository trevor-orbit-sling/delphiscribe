import Cairo from 'cairo';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {OVERLAY_PALETTES, RecordingWave, WAVE_BASELINE, WAVE_HEIGHT, setInk} from './wave.js';

const PADDING = 12;
const RIM_INSET = 1.5;
const INSET = PADDING + RIM_INSET;
const HALO_SPREAD = 24;
const HALO_EDGE_INSET = 7;
const HALO_STROKES = [[48, 0.08], [36, 0.12], [26, 0.19], [16, 0.25], [8, 0.34]];
const DEFAULT_PALETTE = OVERLAY_PALETTES.get('ice');

function roundedOutline(canvas, left, top, right, bottom, cornerRadius) {
    const radius = Math.min(cornerRadius, (right - left) / 2, (bottom - top) / 2);
    canvas.newSubPath();
    canvas.arc(right - radius, top + radius, radius, -Math.PI / 2, 0);
    canvas.arc(right - radius, bottom - radius, radius, 0, Math.PI / 2);
    canvas.arc(left + radius, bottom - radius, radius, Math.PI / 2, Math.PI);
    canvas.arc(left + radius, top + radius, radius, Math.PI, 3 * Math.PI / 2);
    canvas.closePath();
}

export class Overlay {
    constructor() {
        this._halo = ['top', 'right', 'bottom', 'left'].map(edge => {
            const actor = this._actor(`delphiscribe-halo-${edge}`);
            const strip = {actor, x: 0, y: 0};
            actor.connect('repaint', () => this._paintHalo(strip));
            return strip;
        });
        this._haloEnabled = false;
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
            for (const {actor} of this._halo) {
                if (actor.visible)
                    actor.opacity = this._wave.haloOpacity;
            }
            if (!moving)
                this._timeline.stop();
        });
        this._frame.connect('repaint', () => this._paintFrame());
        this._trace.connect('repaint', () => {
            const [width] = this._trace.get_surface_size();
            const canvas = this._trace.get_context();
            const frameWidth = this._frame.width;
            this._wave.draw(canvas, width, WAVE_BASELINE, this._palette,
                INSET - (frameWidth - width) / 2, frameWidth - 2 * INSET);
            canvas.$dispose();
        });
        this._signals = [
            [this._settings, this._settings.connect('changed::enable-animations', () => this._layout())],
            [Main.layoutManager, Main.layoutManager.connect('monitors-changed', () => this._layout())],
        ];
        this._windowSignals = [];
        this._window = null;
        this._phase = 'idle';
        this._loadAppearance();
    }

    _actor(name) {
        const actor = new St.DrawingArea({name, reactive: false, can_focus: false, visible: false});
        Main.layoutManager.addChrome(actor, {trackFullscreen: false});
        return actor;
    }

    show(window, phase) {
        if (window !== this._window) {
            this.hide();
            this._window = window;
            this._windowSignals = ['position-changed', 'size-changed']
                .map(signal => window.connect(signal, () => this._layout()));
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
            const palette = OVERLAY_PALETTES.get(preferences?.overlay_color) ?? DEFAULT_PALETTE;
            if (this._palette !== palette) {
                this._palette = palette;
                this._frame.queue_repaint();
                for (const {actor} of this._halo)
                    actor.queue_repaint();
            }
            const haloEnabled = preferences?.overlay_particles === true;
            if (this._haloEnabled !== haloEnabled) {
                this._haloEnabled = haloEnabled;
                this._layout();
            }
            this._feedback = preferences?.live_feedback !== false;
            if (!this._feedback)
                this.clearTranscript();
            this._trace.queue_repaint();
        });
    }

    levels(levels) {
        if ((!this._trace.visible && !this._halo[0].actor.visible) || levels.length !== 6)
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
        for (const {actor} of this._halo)
            actor.destroy();
        this._trace.destroy();
        this._caption.destroy();
        this._frame.destroy();
    }

    _stopMotion() {
        this._timeline.stop();
        this._wave.reset();
        this._hideTrace();
        for (const {actor} of this._halo)
            actor.hide();
    }

    _hideTrace() {
        if (this._trace.visible) {
            this._trace.hide();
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
        this._layoutHalo(rect, monitor);
        const width = Math.min(320, rect.width - 42);
        if (width < 48) {
            if (this._haloEnabled)
                this._hideTrace();
            else
                this._stopMotion();
            return;
        }
        const changed = !this._trace.visible || this._trace.width !== width;
        this._trace.set_position(rect.x + (rect.width - width) / 2,
            rect.y + rect.height - RIM_INSET - WAVE_BASELINE);
        this._trace.set_size(width, WAVE_HEIGHT);
        this._trace.opacity = this._frame.opacity;
        this._trace.show();
        if (changed)
            this._frame.queue_repaint();
    }

    _layoutHalo(rect, monitor) {
        if (!this._haloEnabled) {
            for (const {actor} of this._halo)
                actor.hide();
            return;
        }

        const {width, height} = rect;
        const spread = HALO_SPREAD;
        const edgeInset = Math.min(HALO_EDGE_INSET, Math.floor(Math.min(width, height) / 4));
        // Keep the band outside the editor except where the monitor clips that edge.
        const top = monitor && rect.y <= monitor.y + 2 ? edgeInset : 0;
        const right = monitor && rect.x + width >= monitor.x + monitor.width - 2 ? edgeInset : 0;
        const bottom = monitor && rect.y + height >= monitor.y + monitor.height - 2 ? edgeInset : 0;
        const left = monitor && rect.x <= monitor.x + 2 ? edgeInset : 0;
        const nextOutline = [
            left ? left - spread : RIM_INSET,
            top ? top - spread : RIM_INSET,
            width + (right ? spread - right : -RIM_INSET),
            height + (bottom ? spread - bottom : -RIM_INSET),
            this._radius,
        ];
        const repaint = nextOutline.some((value, index) => value !== this._haloOutline?.[index]);
        this._haloOutline = nextOutline;
        this._haloWidth = width;

        // Four strips keep the transparent center out of the Cairo surfaces.
        const middleHeight = height - top - bottom;
        const layouts = [
            [-spread, -spread, width + 2 * spread, spread + top],
            [width - right, top, spread + right, middleHeight],
            [-spread, height - bottom, width + 2 * spread, spread + bottom],
            [-spread, top, spread + left, middleHeight],
        ];
        for (const [index, strip] of this._halo.entries()) {
            const [x, y, stripWidth, stripHeight] = layouts[index];
            const {actor} = strip;
            const moved = strip.x !== x || strip.y !== y;
            Object.assign(strip, {x, y});
            actor.set_position(rect.x + x, rect.y + y);
            actor.set_size(stripWidth, stripHeight);
            actor.opacity = this._wave.haloOpacity;
            actor.show();
            if (repaint || moved)
                actor.queue_repaint();
        }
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

    _paintHalo({actor, x, y}) {
        const canvas = actor.get_context();
        canvas.translate(-x, -y);
        roundedOutline(canvas, ...this._haloOutline);
        for (const [spread, alpha] of HALO_STROKES) {
            setInk(canvas, this._palette.rimGlow, alpha, RIM_INSET, this._haloWidth - 2 * RIM_INSET);
            canvas.setLineWidth(spread);
            canvas.strokePreserve();
        }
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
            setInk(canvas, this._palette.rimGlow, spread >= 14 ? 0.03 : 0.06, inset, inkWidth);
            canvas.setLineWidth(spread);
            canvas.strokePreserve();
        }
        if (this._trace.visible) {
            const trace = this._trace.width;
            canvas.newPath();
            canvas.setFillRule(Cairo.FillRule.EVEN_ODD);
            canvas.rectangle(0, 0, width, height);
            canvas.rectangle((width - trace) / 2, bottom - 2, trace, 4);
            canvas.clip();
            outline();
        }
        setInk(canvas, this._palette.rim, 1, inset, inkWidth);
        canvas.setLineWidth(2);
        canvas.stroke();
        canvas.$dispose();
    }
}
