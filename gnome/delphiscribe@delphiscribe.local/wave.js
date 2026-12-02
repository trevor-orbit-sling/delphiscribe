import Cairo from 'cairo';

export const WAVE_HEIGHT = 50;
export const WAVE_BASELINE = 40;

const BAND_COUNT = 6;
const REST_THRESHOLD = 0.025;
const PARTICLE_THRESHOLD = 0.16;
const MAX_PARTICLES = 7;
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
        this._particles = [];
        this._particlesEnabled = false;
        this.reset();
    }

    reset() {
        this._values.fill(0);
        this._targets.fill(0);
        this._time = null;
        this._phase = 0;
        this._loudness = 0;
        this._particleWait = 0;
        this._particles.length = 0;
    }

    setParticles(enabled) {
        this._particlesEnabled = enabled;
        if (!enabled)
            this._particles.length = 0;
    }

    setAudio(bands, level) {
        const loudness = Number.isFinite(level) ? clamp(level) : 0;
        this._loudness = loudness;
        for (let i = 0; i < BAND_COUNT; i++) {
            const band = bands?.[i];
            const amplitude = Number.isFinite(band) ? clamp((band - 2) / 16) : loudness;
            this._targets[i] = Math.max(amplitude, loudness * 0.65);
        }
        return this._targets.some(value => value > REST_THRESHOLD);
    }

    tick(now) {
        const delta = this._time === null ? 1 / 60 : Math.min(0.05, now - this._time);
        this._time = now;
        let peak = 0;
        for (let i = 0; i < BAND_COUNT; i++) {
            const previous = this._values[i];
            const target = this._targets[i];
            const timeConstant = target > previous ? 0.048 : 0.12;
            this._values[i] += (target - previous) * (1 - Math.exp(-delta / timeConstant));
            peak = Math.max(peak, this._values[i]);
        }
        this._phase = (this._phase + delta * (1.25 + peak * 0.8)) % 1;
        if (this._particlesEnabled)
            this._tickParticles(delta, peak);

        if (peak <= REST_THRESHOLD &&
            this._targets.every(value => value <= REST_THRESHOLD) && !this._particles.length) {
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

    _tickParticles(delta, peak) {
        for (let index = this._particles.length - 1; index >= 0; index--) {
            const particle = this._particles[index];
            particle.age += delta;
            if (particle.age >= particle.life)
                this._particles.splice(index, 1);
        }
        this._particleWait -= delta;
        const energy = Math.min(peak, this._loudness);
        if (energy < PARTICLE_THRESHOLD || this._particleWait > 0 || this._particles.length >= MAX_PARTICLES)
            return;

        const x = 0.27 + 0.46 * Math.random();
        const y = Math.max(8, WAVE_BASELINE - this._height(x) - 3);
        this._particles.push({
            x,
            y,
            age: 0,
            life: 0.32 + 0.14 * Math.random(),
            drift: (Math.random() - 0.5) * 0.11,
            lift: Math.min(y - 3, 9 + 8 * energy),
            radius: 0.8 + 0.75 * Math.random(),
            alpha: 0.4 + 0.5 * energy,
        });
        this._particleWait = 0.15 - 0.085 * energy;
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

        for (const particle of this._particles) {
            const progress = particle.age / particle.life;
            const x = (particle.x + particle.drift * progress) * width;
            const y = particle.y - particle.lift * progress;
            const alpha = Math.sin(Math.PI * progress) * particle.alpha;
            setInk(cr, palette.trace, alpha, gradientLeft, gradientWidth);
            cr.arc(x, y, particle.radius, 0, TAU);
            cr.fill();
        }
    }
}
