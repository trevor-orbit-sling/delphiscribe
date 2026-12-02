import Cairo from 'cairo';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {OVERLAY_PALETTES, RecordingWave, WAVE_BASELINE, WAVE_HEIGHT, setInk} from './wave.js';

const PADDING = 12;
const INSET = PADDING + 1.5;
const DEFAULT_PALETTE = OVERLAY_PALETTES.get('ice');

export class Overlay {
    constructor() {
        this._frame = this._actor('delphiscribe-rim');
        this._trace = this._actor('delphiscribe-wave');
        this._wave = new RecordingWave();
        this._palette = DEFAULT_PALETTE;
        const xdgConfig = GLib.getenv('XDG_CONFIG_HOME');
        const config = xdgConfig && GLib.path_is_absolute(xdgConfig)
            ? xdgConfig : GLib.build_filenamev([GLib.get_home_dir(), '.config']);
        this._preferences = Gio.File.new_for_path(GLib.build_filenamev([config, 'delphiscribe', 'settings.json']));
        this._settings = new Gio.Settings({schema_id: 'org.gnome.desktop.interface'});
        this._timeline = new Clutter.Timeline({
            actor: this._trace, duration: 1000, repeat_count: -1,
        });
        this._timeline.connect('new-frame', () => {
            const moving = this._wave.tick(GLib.get_monotonic_time() / 1e6);
            this._trace.queue_repaint();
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
            }
            this._wave.setParticles(preferences?.overlay_particles === true);
            this._trace.queue_repaint();
        });
    }

    levels(levels) {
        if (!this._trace.visible || levels.length !== 6)
            return;
        const volume = Math.max(...levels);
        const bands = levels.map(level => 2 + 16 * level);
        this._frame.opacity = Math.round(192 + 63 * volume);
        this._trace.opacity = this._frame.opacity;
        if (this._wave.setAudio(bands, volume) && !this._timeline.is_playing())
            this._timeline.start();
    }

    hide() {
        for (const signal of this._windowSignals)
            this._window.disconnect(signal);
        this._windowSignals = [];
        this._window = null;
        this._phase = 'idle';
        this._frame.hide();
        this._hideTrace();
    }

    destroy() {
        this.hide();
        this._appearanceLoad?.cancel();
        this._appearanceLoad = null;
        for (const [object, signal] of this._signals)
            object.disconnect(signal);
        this._trace.destroy();
        this._frame.destroy();
    }

    _hideTrace() {
        this._timeline.stop();
        this._wave.reset();
        if (this._trace.visible) {
            this._trace.hide();
            this._frame.queue_repaint();
        }
    }

    _layout() {
        if (!this._window)
            return;
        const rect = this._window.get_frame_rect();
        if (rect.width < 12 || rect.height < 12)
            return;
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

        const width = Math.min(320, rect.width - 42);
        if (this._phase !== 'recording' || width < 48 || !this._settings.get_boolean('enable-animations')) {
            this._hideTrace();
            return;
        }
        const changed = !this._trace.visible || this._trace.width !== width;
        this._trace.set_position(rect.x + (rect.width - width) / 2,
            rect.y + rect.height - 1.5 - WAVE_BASELINE);
        this._trace.set_size(width, WAVE_HEIGHT);
        this._trace.opacity = this._frame.opacity;
        this._trace.show();
        if (changed)
            this._frame.queue_repaint();
    }

    _paintFrame() {
        const [width, height] = this._frame.get_surface_size();
        const inset = INSET;
        const right = width - inset;
        const bottom = height - inset;
        if (right <= inset || bottom <= inset)
            return;
        const canvas = this._frame.get_context();
        const radius = Math.min(this._radius, (right - inset) / 2, (bottom - inset) / 2);
        const inkWidth = right - inset;
        const outline = () => {
            canvas.newSubPath();
            canvas.arc(right - radius, inset + radius, radius, -Math.PI / 2, 0);
            canvas.arc(right - radius, bottom - radius, radius, 0, Math.PI / 2);
            canvas.arc(inset + radius, bottom - radius, radius, Math.PI / 2, Math.PI);
            canvas.arc(inset + radius, inset + radius, radius, Math.PI, 3 * Math.PI / 2);
            canvas.closePath();
        };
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
