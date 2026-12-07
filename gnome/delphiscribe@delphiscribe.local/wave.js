import Cairo from 'cairo';

export const WAVE_HEIGHT = 50;
export const WAVE_BASELINE = 40;
export const OVERLAY_STYLES = ['wave', 'silk', 'embers', 'pills', 'pulse'];
export const PILL_COUNT = 13;
export const PILL_GAP = 12;
export const PILLS_WIDTH = PILL_COUNT * PILL_GAP + 28;
export const PILLS_HEIGHT = 52;
export const EMBERS_MAX_HEIGHT = 110;

const BAND_COUNT = 6;
const REST_THRESHOLD = 0.025;
const HALO_NOISE_FLOOR = 0.035;
const HALO_LEVEL_RANGE = 0.35;
const TAU = 2 * Math.PI;
const MAX_EMBERS = 160;
const EMBER_RATE = 110;
const ONSET_RISE = 0.1;
const ONSET_FLOOR = 0.08;
const PULSE_TAIL = 90;
const SILK_STRANDS = [
    {cycles: 1.6, speed: 0.5, alpha: 1},
    {cycles: 2.35, speed: -0.75, alpha: 0.7},
    {cycles: 3.2, speed: 1.1, alpha: 0.5},
];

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

/** Builds a palette from a `#rrggbb` color, or returns null when it isn't one. */
export function customPalette(hex) {
    const match = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/iu.exec(hex ?? '');
    if (!match)
        return null;
    const color = rgb(...match.slice(1).map(part => parseInt(part, 16)));
    const mix = (amount, toward) => color.map(value => value + (toward - value) * amount);
    return {
        rim: [mix(0.35, 1)], rimGlow: [mix(0.25, 0)],
        trace: [mix(0.2, 1)], traceGlow: [mix(0.2, 0)],
    };
}

/** How far the rim fades out, and the trace fades in, at each end of the bottom gap. */
export function gapFeather(width) {
    return Math.min(36, width / 4);
}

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

function colorAt(colors, progress) {
    if (colors.length === 1)
        return colors[0];
    const offset = clamp(progress) * (colors.length - 1);
    const index = Math.min(Math.floor(offset), colors.length - 2);
    const blend = offset - index;
    return colors[index].map((value, channel) =>
        value * (1 - blend) + colors[index + 1][channel] * blend);
}

export function roundedOutline(cr, left, top, right, bottom, cornerRadius) {
    const radius = Math.max(0, Math.min(cornerRadius, (right - left) / 2, (bottom - top) / 2));
    cr.newSubPath();
    cr.arc(right - radius, top + radius, radius, -Math.PI / 2, 0);
    cr.arc(right - radius, bottom - radius, radius, 0, Math.PI / 2);
    cr.arc(left + radius, bottom - radius, radius, Math.PI / 2, Math.PI);
    cr.arc(left + radius, top + radius, radius, Math.PI, 3 * Math.PI / 2);
    cr.closePath();
}

/** Walks the rim outward from the bottom centre, along the right half, up to the top centre. */
function rimPoint(outline, distance) {
    const [left, top, right, bottom, cornerRadius] = outline;
    const radius = Math.min(cornerRadius, (right - left) / 2, (bottom - top) / 2);
    const centre = (left + right) / 2;
    const run = centre - left - radius;
    const arc = Math.PI * radius / 2;
    const side = bottom - top - 2 * radius;
    let rest = distance;
    if (rest < run)
        return [centre + rest, bottom];
    rest -= run;
    if (rest < arc) {
        const angle = Math.PI / 2 - rest / Math.max(radius, 1e-3);
        return [right - radius + radius * Math.cos(angle), bottom - radius + radius * Math.sin(angle)];
    }
    rest -= arc;
    if (rest < side)
        return [right, bottom - radius - rest];
    rest -= side;
    if (rest < arc) {
        const angle = -rest / Math.max(radius, 1e-3);
        return [right - radius + radius * Math.cos(angle), top + radius + radius * Math.sin(angle)];
    }
    rest -= arc;
    return [right - radius - Math.min(rest, run), top];
}

function halfPerimeter(outline) {
    const [left, top, right, bottom, cornerRadius] = outline;
    const radius = Math.min(cornerRadius, (right - left) / 2, (bottom - top) / 2);
    return (right - left) - 2 * radius + Math.PI * radius + (bottom - top) - 2 * radius;
}

export class RecordingWave {
    constructor() {
        this._values = Array(BAND_COUNT).fill(0);
        this._targets = Array(BAND_COUNT).fill(0);
        this._embers = [];
        this._pulses = [];
        this.style = 'wave';
        this.pulseLength = 4000;
        this.reset();
    }

    reset() {
        this._values.fill(0);
        this._targets.fill(0);
        this._time = null;
        this._phase = 0;
        this._silk = SILK_STRANDS.map((_, index) => index / SILK_STRANDS.length);
        this._peak = 0;
        this._halo = 0;
        this._haloTarget = 0;
        this._valley = 0;
        this._armed = true;
        this._crest = 0;
        this._emberDebt = 0;
        this._embers.length = 0;
        this._pulses.length = 0;
    }

    setAudio(levels, level) {
        const loudness = Number.isFinite(level) ? clamp(level) : 0;
        // Audio levels are already scaled RMS. Lift quieter syllables above the noise floor.
        this._haloTarget = Math.sqrt(clamp((loudness - HALO_NOISE_FLOOR) / HALO_LEVEL_RANGE));
        for (let i = 0; i < BAND_COUNT; i++) {
            const amplitude = Number.isFinite(levels[i]) ? clamp(levels[i]) : loudness;
            this._targets[i] = Math.max(amplitude, loudness * 0.65);
        }
        // A syllable is a clear rise from the last dip. Re-arm once it has fallen back.
        if (this._armed) {
            this._valley = Math.min(this._valley, loudness);
            if (loudness > ONSET_FLOOR && loudness - this._valley > ONSET_RISE) {
                if (this.style === 'pulse')
                    this._pulses.push({distance: 0, strength: clamp(loudness * 1.4)});
                this._armed = false;
                this._crest = loudness;
            }
        } else {
            this._crest = Math.max(this._crest, loudness);
            if (loudness < this._crest * 0.6) {
                this._armed = true;
                this._valley = loudness;
            }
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
        this._peak = peak;
        this._phase = (this._phase + delta * (1.25 + peak * 0.8)) % 1;
        for (const [index, strand] of SILK_STRANDS.entries())
            this._silk[index] = (this._silk[index] + delta * strand.speed * (1 + peak * 1.2) + 1) % 1;
        const haloResponse = this._haloTarget > this._halo ? 0.08 : 0.19;
        this._halo += (this._haloTarget - this._halo) * (1 - Math.exp(-delta / haloResponse));

        if (this.style === 'embers')
            this._tickEmbers(delta);
        else
            this._embers.length = 0;
        if (this.style === 'pulse')
            this._tickPulses(delta);
        else
            this._pulses.length = 0;

        if (peak <= REST_THRESHOLD && this._halo <= REST_THRESHOLD &&
            this._targets.every(value => value <= REST_THRESHOLD) &&
            !this._embers.length && !this._pulses.length) {
            this.reset();
            return false;
        }
        return true;
    }

    _tickEmbers(delta) {
        this._emberDebt += delta * EMBER_RATE * this._halo;
        while (this._emberDebt >= 1) {
            this._emberDebt--;
            // Favour the bands that are loudest right now.
            for (let attempt = 0; attempt < 6; attempt++) {
                const progress = 0.06 + Math.random() * 0.88;
                const amplitude = this._amplitude(progress);
                if (Math.random() >= 0.2 + amplitude)
                    continue;
                const life = 0.8 + Math.random() * 1.1;
                this._embers.push({
                    progress, drift: 0, rise: 2, life, maxLife: life,
                    driftSpeed: (Math.random() - 0.5) * 14,
                    riseSpeed: 26 + 70 * amplitude * Math.random(),
                    size: 0.8 + Math.random() * 1.6, seed: Math.random() * 9,
                });
                break;
            }
        }
        if (this._embers.length > MAX_EMBERS)
            this._embers.splice(0, this._embers.length - MAX_EMBERS);
        const drag = 0.6 ** delta;
        this._embers = this._embers.filter(ember => {
            ember.life -= delta;
            ember.riseSpeed *= drag;
            ember.drift += (ember.driftSpeed + 7 * Math.sin(this._time * 2.6 + ember.seed)) * delta;
            ember.rise += ember.riseSpeed * delta;
            return ember.life > 0;
        });
    }

    _tickPulses(delta) {
        this._pulses = this._pulses.filter(pulse => {
            pulse.distance += delta * (300 + 260 * pulse.strength);
            return pulse.distance - PULSE_TAIL <= this.pulseLength;
        });
    }

    _amplitude(progress) {
        const band = clamp(progress) * (BAND_COUNT - 1);
        const index = Math.min(Math.floor(band), BAND_COUNT - 2);
        const blend = band - index;
        return this._values[index] * (1 - blend) + this._values[index + 1] * blend;
    }

    _height(progress) {
        const taper = Math.sin(Math.PI * progress) ** 2;
        const carrier = 0.5 + 0.4 * Math.sin(TAU * (2.2 * progress - this._phase)) +
            0.1 * Math.sin(TAU * (3.1 * progress + this._phase));
        return 37 * this._amplitude(progress) * taper * carrier;
    }

    /** The original single trace, drawn across a gap in the bottom rim. */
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

    /** Three thin strands that cross each other in the bottom gap. */
    drawSilk(cr, width, baseline, palette, gradientLeft, gradientWidth) {
        // Draw on a layer, then fade both ends so the strands blend into the rim.
        cr.pushGroup();
        cr.setOperator(Cairo.Operator.ADD);
        const pointCount = 80;
        for (const [index, strand] of SILK_STRANDS.entries()) {
            const phase = this._silk[index];
            cr.moveTo(0, baseline);
            for (let i = 1; i <= pointCount; i++) {
                const progress = i / pointCount;
                const taper = Math.sin(Math.PI * progress) ** 2;
                const swing = Math.sin(TAU * (strand.cycles * progress - phase));
                const idle = 0.8 * taper * (1 - this._halo) * Math.sin(TAU * (2 * progress - phase));
                const lift = 30 * this._amplitude(progress) * taper * (swing > 0 ? swing : swing * 0.3);
                cr.lineTo(width * progress, baseline - lift - idle);
            }
            setInk(cr, palette.traceGlow, 0.13 * strand.alpha, gradientLeft, gradientWidth);
            cr.setLineWidth(7);
            cr.strokePreserve();
            setInk(cr, palette.trace, 0.9 * strand.alpha, gradientLeft, gradientWidth);
            cr.setLineWidth(1.4);
            cr.stroke();
        }
        cr.setOperator(Cairo.Operator.OVER);
        cr.popGroupToSource();
        const feather = gapFeather(width) / width;
        const fade = new Cairo.LinearGradient(0, 0, width, 0);
        for (const [stop, alpha] of [[0, 0], [feather, 1], [1 - feather, 1], [1, 0]])
            fade.addColorStopRGBA(stop, 0, 0, 0, alpha);
        cr.mask(fade);
    }

    /** Sparks rising inside the window from its bottom edge. Clips to the rounded corners. */
    drawEmbers(cr, width, height, palette, radius) {
        roundedOutline(cr, 0, -2 * radius, width, height, radius);
        cr.clip();
        const glowHeight = Math.min(30, height);
        const glowColor = colorAt(palette.traceGlow, 0.5);
        const glow = new Cairo.LinearGradient(0, height, 0, height - glowHeight);
        glow.addColorStopRGBA(0, ...glowColor, 0.28 * this._halo);
        glow.addColorStopRGBA(1, ...glowColor, 0);
        cr.setSource(glow);
        cr.rectangle(0, height - glowHeight, width, glowHeight);
        cr.fill();

        cr.setOperator(Cairo.Operator.ADD);
        for (const ember of this._embers) {
            const age = 1 - ember.life / ember.maxLife;
            const alpha = Math.min(1, age * 8) * (1 - age) ** 1.3;
            const x = width * ember.progress + ember.drift;
            const y = height - ember.rise;
            cr.setSourceRGBA(...colorAt(palette.traceGlow, ember.progress), 0.18 * alpha);
            cr.arc(x, y, ember.size * 3.2, 0, TAU);
            cr.fill();
            cr.setSourceRGBA(...colorAt(palette.trace, ember.progress), 0.95 * alpha);
            cr.arc(x, y, ember.size, 0, TAU);
            cr.fill();
        }
        cr.setOperator(Cairo.Operator.OVER);
    }

    /** A mirrored equaliser on a dark capsule, low frequencies in the middle. */
    drawPills(cr, width, height, palette) {
        const centreX = width / 2;
        const centreY = height / 2;
        const plateWidth = PILL_COUNT * PILL_GAP + 16;
        const presence = Math.min(1, this._halo * 3 + 0.25);
        cr.setSourceRGBA(0.03, 0.043, 0.06, 0.62 * presence);
        roundedOutline(cr, centreX - plateWidth / 2, centreY - 18, centreX + plateWidth / 2, centreY + 18, 18);
        cr.fill();
        const middle = (PILL_COUNT - 1) / 2;
        for (let i = 0; i < PILL_COUNT; i++) {
            const distance = Math.abs(i - middle) / middle;
            const amplitude = this._amplitude(distance * 0.95);
            const shimmer = 0.85 + 0.15 * Math.sin(TAU * (this._phase * 2 + i * 0.17));
            const barHeight = 4 + 26 * amplitude * (1 - 0.35 * distance) * shimmer;
            const x = centreX + (i - middle) * PILL_GAP;
            const progress = i / (PILL_COUNT - 1);
            const glow = 2 + 3 * amplitude;
            cr.setSourceRGBA(...colorAt(palette.traceGlow, progress), 0.28 * presence * (0.4 + amplitude));
            roundedOutline(cr, x - 2.5 - glow, centreY - barHeight / 2 - glow,
                x + 2.5 + glow, centreY + barHeight / 2 + glow, 2.5 + glow);
            cr.fill();
            cr.setSourceRGBA(...colorAt(palette.trace, progress), presence * (0.55 + 0.45 * amplitude));
            roundedOutline(cr, x - 2.5, centreY - barHeight / 2, x + 2.5, centreY + barHeight / 2, 2.5);
            cr.fill();
        }
    }

    /**
     * Light that travels around the rim from the bottom centre on each syllable.
     * `outline` is [left, top, right, bottom, radius] in the caller's coordinates.
     */
    drawPulse(cr, outline, palette) {
        const [left, top, right, bottom, radius] = outline;
        if (this._halo > 0.002) {
            for (const [size, alpha] of [[28, 0.06], [16, 0.10], [8, 0.16]]) {
                roundedOutline(cr, left, top, right, bottom, radius);
                setInk(cr, palette.rimGlow, alpha * this._halo * 0.8, left, right - left);
                cr.setLineWidth(size);
                cr.stroke();
            }
        }
        if (!this._pulses.length)
            return;
        const half = halfPerimeter(outline);
        const centre = (left + right) / 2;
        const segment = 5;
        const segments = PULSE_TAIL / segment;
        const glowColor = colorAt(palette.traceGlow, 0.5);
        cr.setOperator(Cairo.Operator.ADD);
        cr.setLineCap(Cairo.LineCap.ROUND);
        for (const pulse of this._pulses) {
            const fade = (1 - Math.min(1, pulse.distance / half)) ** 0.7 * pulse.strength;
            for (const direction of [1, -1]) {
                for (let j = 0; j < segments; j++) {
                    const end = Math.min(pulse.distance - j * segment, half);
                    if (end <= 0)
                        break;
                    const [x0, y0] = rimPoint(outline, Math.max(0, end - segment));
                    const [x1, y1] = rimPoint(outline, end);
                    const mirror = x => direction > 0 ? x : 2 * centre - x;
                    const alpha = fade * (1 - j / segments);
                    const progress = 0.5 + direction * 0.5 * end / half;
                    cr.moveTo(mirror(x0), y0);
                    cr.lineTo(mirror(x1), y1);
                    cr.setSourceRGBA(...glowColor, 0.22 * alpha);
                    cr.setLineWidth(10);
                    cr.strokePreserve();
                    cr.setSourceRGBA(...colorAt(palette.trace, progress), 0.95 * alpha);
                    cr.setLineWidth(2.6);
                    cr.stroke();
                }
            }
        }
        cr.setOperator(Cairo.Operator.OVER);
    }
}

export {halfPerimeter};
