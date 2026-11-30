// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { SOUNDS } from "../sounds";
import {
    LIMITER_CEILING,
    LIMITER_KNEE,
    LIMITER_MAX_OUT,
    MAX_VOICES,
    VoiceGate,
    limiterCurve,
    limiterCurveValue,
    limiterOutput,
} from "../sound-limiter";
import { synthLoad, synthParamsFor } from "../synth-fallback";
import { DEFAULT_MASTER_VOLUME } from "../sound-defaults";

const EVENT_CATEGORIES = ["success", "info", "warning", "error"] as const;

describe("why a burst of tones clipped", () => {
    it("one event tone is nowhere near full scale, at the default or the highest master volume", () => {
        for (const c of EVENT_CATEGORIES) {
            expect(synthParamsFor(c).peak * DEFAULT_MASTER_VOLUME).toBeLessThanOrEqual(0.3);
            expect(synthParamsFor(c).peak * 1).toBeLessThanOrEqual(0.5);
        }
    });

    it("four tones sounding together pass full scale: the four categories at the default volume, any four at the highest", () => {
        const sum = (master: number) => EVENT_CATEGORIES.reduce((s, c) => s + synthParamsFor(c).peak * master, 0);
        expect(sum(DEFAULT_MASTER_VOLUME)).toBeGreaterThan(1);
        expect(4 * 0.5 * 1).toBeGreaterThan(1);
    });
});

describe("the limiter curve", () => {
    it("leaves a single tone as it is", () => {
        for (const x of [0, 0.1, 0.3, 0.5, LIMITER_KNEE, -0.3, -LIMITER_KNEE]) expect(limiterCurveValue(x)).toBe(x);
    });

    it("never goes past its ceiling, for any sum a bus can carry", () => {
        const table = limiterCurve();
        expect(Math.max(...table)).toBeLessThanOrEqual(LIMITER_MAX_OUT);
        expect(Math.min(...table)).toBeGreaterThanOrEqual(-LIMITER_MAX_OUT);
        expect(LIMITER_MAX_OUT).toBeLessThan(0.9);
        expect(LIMITER_MAX_OUT).toBeLessThan(LIMITER_CEILING);
        for (const x of [0.7, 1, 2, 10, 100, -3]) expect(Math.abs(limiterOutput(x))).toBeLessThanOrEqual(LIMITER_MAX_OUT + 1e-9);
    });

    it("rises with its input and is odd: a louder sum is never quieter, and a negative sample mirrors a positive one", () => {
        let last = -Infinity;
        for (let i = -100; i <= 100; i++) {
            const y = limiterCurveValue(i / 50);
            expect(y).toBeGreaterThanOrEqual(last);
            last = y;
            expect(limiterCurveValue(-i / 50)).toBeCloseTo(-y, 10);
        }
    });
});

describe("the voice cap", () => {
    it("takes up to the cap, refuses the next, and takes one again when a tone has ended", () => {
        const gate = new VoiceGate();
        for (let i = 0; i < MAX_VOICES; i++) expect(gate.take(1000 + i, 250, 0.3).ok).toBe(true);
        expect(gate.take(1010, 250, 0.3)).toMatchObject({ ok: false, voices: MAX_VOICES });
        expect(gate.take(1000 + 251, 250, 0.3).ok).toBe(true);
    });

    it("adds up the tones sounding, this one included", () => {
        const gate = new VoiceGate();
        gate.take(0, 250, 0.3);
        expect(gate.take(10, 250, 0.4)).toMatchObject({ ok: true, voices: 2 });
        expect(gate.take(20, 250, 0.5).peak).toBeCloseTo(1.2);
    });
});

describe("a burst of ten turn endings and tool tones from several agents", () => {
    it("stays under 0.9 of full scale after the cap and the limiter, at the highest master volume", () => {
        const gate = new VoiceGate();
        const events = Object.values(SOUNDS).filter((s) => s.source === "event");
        let worst = 0;
        for (let i = 0; i < 10; i++) {
            const def = events[i % events.length];
            // The gate takes it at the master volume 1 and the sum of the tone's notes' peaks (two notes overlap).
            const load = synthLoad(def.category);
            const take = gate.take(i * 20, load.lengthMs, load.peak * 1);
            if (!take.ok) continue;
            worst = Math.max(worst, Math.abs(limiterOutput(take.peak)));
        }
        expect(worst).toBeGreaterThan(0);
        expect(worst).toBeLessThan(0.9);
    });
});
