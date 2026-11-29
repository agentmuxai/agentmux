// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What keeps the notification tones from clipping. Every sound goes through the master gain to one output, with nothing
 * to stop a sum of tones past full scale: one event tone peaks at 0.5 of full scale before the master volume
 * (0.6 by default), so one tone is far from clipping, but four sounding together at a higher master volume are.
 * Two parts, both on the one bus:
 *
 *   - a soft limiter after the master gain: a curve that leaves the signal as it is up to `LIMITER_KNEE` and bends
 *     what is above it toward `LIMITER_CEILING`, so the output never goes past `LIMITER_MAX_OUT` however loud the sum.
 *     A single tone (at most 0.5) is below the knee and is not changed.
 *   - a cap on event tones sounding together (`MAX_VOICES`): a tone past it is not played, which for a burst of
 *     turn endings is the same news said once more.
 */

/** Below this level the limiter changes nothing. */
export const LIMITER_KNEE = 0.6;
/** The level the curve approaches. */
export const LIMITER_CEILING = 0.95;
/** The most the curve gives for any input the node can see (an input past full scale is held to full scale's value). */
export const LIMITER_MAX_OUT = limiterCurveValue(1);

/** The limiter's output for an input level `x` (a sample, -1 to 1). Odd, continuous, slope 1 at the knee. */
export function limiterCurveValue(x: number): number {
    const a = Math.abs(x);
    if (a <= LIMITER_KNEE) return x;
    const room = LIMITER_CEILING - LIMITER_KNEE;
    return Math.sign(x) * (LIMITER_KNEE + room * Math.tanh((a - LIMITER_KNEE) / room));
}

/** What the node outputs for a sample of any size: an input past full scale is held to full scale's value. */
export function limiterOutput(x: number): number {
    return limiterCurveValue(Math.max(-1, Math.min(1, x)));
}

/** The table a WaveShaperNode reads: the curve over -1 to 1. */
export function limiterCurve(points = 2049): Float32Array {
    const curve = new Float32Array(points);
    for (let i = 0; i < points; i++) curve[i] = limiterCurveValue((i / (points - 1)) * 2 - 1);
    return curve;
}

/** The limiter as a node: connect the master gain to it and it to the destination. */
export function createLimiter(ctx: AudioContext): WaveShaperNode {
    const node = ctx.createWaveShaper();
    node.curve = limiterCurve() as Float32Array<ArrayBuffer>;
    node.oversample = "2x";
    return node;
}

/** The most event tones that sound at once. */
export const MAX_VOICES = 3;

export interface VoiceTake {
    ok: boolean;
    /** Tones sounding, this one included when it was taken. */
    voices: number;
    /** What the tones sounding add up to before the limiter (full scale is 1), this one included when it was taken. */
    peak: number;
}

/** The event tones sounding now: each is taken for its length, and refused while `MAX_VOICES` are. */
export class VoiceGate {
    private live: { until: number; peak: number }[] = [];

    take(nowMs: number, lengthMs: number, peak: number): VoiceTake {
        this.live = this.live.filter((v) => v.until > nowMs);
        const sum = this.live.reduce((s, v) => s + v.peak, 0);
        if (this.live.length >= MAX_VOICES) return { ok: false, voices: this.live.length, peak: sum };
        this.live.push({ until: nowMs + lengthMs, peak });
        return { ok: true, voices: this.live.length, peak: sum + peak };
    }

    reset(): void {
        this.live = [];
    }
}
