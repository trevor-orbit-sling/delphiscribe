import Cairo from 'cairo';

export const WAVE_HEIGHT = 50;
export const WAVE_BASELINE = 40;

const BAND_COUNT = 6;
const REST_THRESHOLD = 0.025;
const HALO_NOISE_FLOOR = 0.035;
const HALO_LEVEL_RANGE = 0.35;
const TAU = 2 * Math.PI;

function clamp(value) {
    return Math.max(0, Math.min(1, value));
}

function rgb(red, green, blue) {
    return [red / 255, green / 255, blue / 255];
}

const RAINBOW = [
    rgb(255, 154, 174), rgb(255, 212, 133), rgb(163, 245, 175), rgb(128, 226, 255),
    rgb(171, 186, 255), rgb(238, 175, 252), rgb(255, 154, 174),
];

export const OVERLAY_PALETTES = new Map([
    ['ice', {
        rim: [[0.69, 0.84, 1]], rimGlow: [[0.26, 0.53, 0.94]],
        trace: [[0.50, 1, 0.85]], traceGlow: [[0.13, 0.73, 0.68]],
    }],
    ['mint', {
        rim: [rgb(155, 245, 191)], rimGlow: [rgb(53, 184, 132)],
        trace: [rgb(159, 255, 197)], traceGlow: [rgb(56, 198, 139)],
    }],
    ['amber', {
        rim: [rgb(255, 211, 133)], rimGlow: [rgb(216, 129, 44)],
        trace: [rgb(255, 222, 158)], traceGlow: [rgb(237, 151, 53)],
    }],
    ['orchid', {
        rim: [rgb(226, 190, 255)], rimGlow: [rgb(159, 108, 220)],
        trace: [rgb(235, 203, 255)], traceGlow: [rgb(182, 119, 236)],
    }],
    ['rainbow', {rim: RAINBOW, rimGlow: RAINBOW, trace: RAINBOW, traceGlow: RAINBOW}],
]);

export function setInk(cr, colors, alpha, left, width) {
    if (colors.length === 1) {
        cr.setSourceRGBA(...colors[0], alpha);
        return;
    }
    const gradient = new Cairo.LinearGradient(left, 0, left + width, 0);
    for (const [index, color] of colors.entries())
        gradient.addColorStopRGBA(index / (colors.length - 1), ...color, alpha);
    cr.setSource(gradient);
}

export class RecordingWave {
    constructor() {
        this._values = Array(BAND_COUNT).fill(0);
        this._targets = Array(BAND_COUNT).fill(0);
        this.reset();
    }

    reset() {
        this._values.fill(0);
        this._targets.fill(0);
        this._time = null;
        this._phase = 0;
        this._halo = 0;
        this._haloTarget = 0;
    }

    get haloOpacity() {
        return Math.round(this._halo * 255);
    }

    setAudio(levels, level) {
        const loudness = Number.isFinite(level) ? clamp(level) : 0;
        // Audio levels are already scaled RMS. Lift quieter syllables above the noise floor.
        this._haloTarget = Math.sqrt(clamp((loudness - HALO_NOISE_FLOOR) / HALO_LEVEL_RANGE));
        for (let i = 0; i < BAND_COUNT; i++) {
            const amplitude = Number.isFinite(levels[i]) ? clamp(levels[i]) : loudness;
            this._targets[i] = Math.max(amplitude, loudness * 0.65);
        }
        return this._targets.some(value => value > REST_THRESHOLD);
    }

    tick(now) {
        const delta = this._time === null ? 1 / 60 : Math.min(0.05, now - this._time);
        this._time = now;
        const attack = 1 - Math.exp(-delta / 0.048);
        const release = 1 - Math.exp(-delta / 0.12);
        const smooth = (previous, target) => previous +
            (target - previous) * (target > previous ? attack : release);
        let peak = 0;
        for (let i = 0; i < BAND_COUNT; i++) {
            this._values[i] = smooth(this._values[i], this._targets[i]);
            peak = Math.max(peak, this._values[i]);
        }
        this._halo = smooth(this._halo, this._haloTarget);
        this._phase = (this._phase + delta * (1.25 + peak * 0.8)) % 1;

        if (peak <= REST_THRESHOLD && this._halo <= REST_THRESHOLD &&
            this._targets.every(value => value <= REST_THRESHOLD)) {
            this.reset();
            return false;
        }
        return true;
    }

    _height(progress) {
        const band = progress * (BAND_COUNT - 1);
        const index = Math.min(Math.floor(band), BAND_COUNT - 2);
        const blend = band - index;
        const amplitude = this._values[index] * (1 - blend) + this._values[index + 1] * blend;
        const taper = Math.sin(Math.PI * progress) ** 2;
        const carrier = 0.5 + 0.4 * Math.sin(TAU * (2.2 * progress - this._phase)) +
            0.1 * Math.sin(TAU * (3.1 * progress + this._phase));
        return 37 * amplitude * taper * carrier;
    }

    draw(cr, width, baseline, palette, gradientLeft, gradientWidth) {
        cr.moveTo(0, baseline);
        const pointCount = 72;
        for (let i = 1; i <= pointCount; i++) {
            const progress = i / pointCount;
            cr.lineTo(width * progress, baseline - this._height(progress));
        }

        for (const [size, alpha] of [[11, 0.07], [7, 0.12], [4, 0.24]]) {
            setInk(cr, palette.traceGlow, alpha, gradientLeft, gradientWidth);
            cr.setLineWidth(size);
            cr.strokePreserve();
        }
        setInk(cr, palette.trace, 1, gradientLeft, gradientWidth);
        cr.setLineWidth(2);
        cr.stroke();
    }
}
