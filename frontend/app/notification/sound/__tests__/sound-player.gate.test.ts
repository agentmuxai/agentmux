// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The player's voice gate runs on the audio context's clock, and counts a two-note tone as both notes
// (PR 8538's follow-ups): a suspended context holds the tones it was given and starts them together when it runs.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MAX_VOICES } from "../sound-limiter";
import { SoundPlayer } from "../sound-player";
import { SOUNDS, type SoundDef } from "../sounds";
import { synthLoad } from "../synth-fallback";

class FakeAudioContext {
    state = "suspended";
    currentTime = 0;
    destination = {};
    /** A context the OS stopped: asking it to resume changes nothing until the test says so. */
    resume = vi.fn(async () => undefined);
    createGain() {
        return { gain: { value: 1, setValueAtTime() {}, exponentialRampToValueAtTime() {} }, connect: (n: unknown) => n };
    }
    createWaveShaper() {
        return { curve: null, oversample: "none", connect: (n: unknown) => n };
    }
    createOscillator() {
        return { type: "sine", frequency: { setValueAtTime() {} }, connect: (n: unknown) => n, start() {}, stop() {} };
    }
}

let ctx: FakeAudioContext;
const tone = (category: SoundDef["category"]): SoundDef => {
    const def = Object.values(SOUNDS).find((s) => s.source === "event" && s.category === category && !s.asset);
    if (!def) throw new Error(`no synth event sound for ${category}`);
    return def;
};

async function primed(): Promise<SoundPlayer> {
    const player = new SoundPlayer();
    await player.prime();
    return player;
}

beforeEach(() => {
    ctx = new FakeAudioContext();
    vi.stubGlobal("AudioContext", function () {
        return ctx;
    });
    vi.stubGlobal("fetch", async () => ({ ok: false, status: 404 }));
    vi.spyOn(console, "warn").mockImplementation(() => {});
});
afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

describe("the voice gate's clock", () => {
    it("refuses the fourth tone while the context is suspended, however much page time passes", async () => {
        const player = await primed();
        const now = vi.spyOn(performance, "now");
        const info = tone("info");
        for (let i = 0; i < MAX_VOICES; i++) {
            now.mockReturnValue(i * 10);
            expect(player.play(info)).not.toBeNull();
        }
        now.mockReturnValue(1000 + 5000); // a second and more of page time: the context's clock has not moved
        expect(player.play(info)).toBeNull();
        expect(player.lastTake).toMatchObject({ ok: false, voices: MAX_VOICES });
    });

    it("takes a tone again once the context's own time has run past the tones it holds", async () => {
        const player = await primed();
        const info = tone("info");
        for (let i = 0; i < MAX_VOICES; i++) player.play(info);
        expect(player.play(info)).toBeNull();
        ctx.state = "running";
        ctx.currentTime = 1; // a second of audio time: each tone's 250 ms are over
        expect(player.play(info)).not.toBeNull();
        expect(player.lastTake.voices).toBe(1);
    });
});

describe("a two-note tone's weight", () => {
    it("counts both notes' peaks in the gate and in what the log line reads", async () => {
        const player = await primed();
        ctx.state = "running";
        player.setMasterGain(1);
        const success = tone("success");
        player.play(success);
        expect(player.lastTake.peak).toBeCloseTo(synthLoad("success").peak);
        expect(player.lastTake.peak).toBeCloseTo(1); // two notes of 0.5
    });

    it("a one-note tone counts one", async () => {
        const player = await primed();
        ctx.state = "running";
        player.setMasterGain(1);
        player.play(tone("info"));
        expect(player.lastTake.peak).toBeCloseTo(0.4);
    });

    it("a two-note tone is held for the second note's onset and decay, not one note's length", () => {
        expect(synthLoad("success").lengthMs).toBeGreaterThan(synthLoad("info").lengthMs);
        expect(synthLoad("error").lengthMs).toBeCloseTo((0.09 + 0.15 + 0.1) * 1000);
    });
});
