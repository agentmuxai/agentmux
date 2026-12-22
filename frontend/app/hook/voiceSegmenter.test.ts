// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    MAX_SEGMENT_MS,
    SILENCE_MS,
    SOFT_PAUSE_MS,
    SOFT_SEGMENT_MS,
    SPEECH_START_RMS,
    createDictationClock,
    createOrdered,
    joinText,
    newVad,
    splitSendIt,
    vadStep,
    worthSending,
} from "./voiceSegmenter";

const LOUD = SPEECH_START_RMS * 2;
const MID = (SPEECH_START_RMS + 0.012) / 2; // above the quiet floor, under the gate
const QUIET = 0.001;
const FRAME_MS = 100;

/** Feeds `ms` of level `rms` a frame at a time from `t`; the time the cut came at, or null, and the time after. */
function feed(v: ReturnType<typeof newVad>, rms: number, ms: number, t: number): { cutAt: number | null; t: number } {
    for (let spent = 0; spent < ms; spent += FRAME_MS) {
        t += FRAME_MS;
        if (vadStep(v, rms, t)) return { cutAt: t, t };
    }
    return { cutAt: null, t };
}

describe("the voice gate", () => {
    it("takes one frame at the floor for speech, and none under it", () => {
        const v = newVad(0);
        vadStep(v, SPEECH_START_RMS - 0.001, 100);
        expect(v.sawSpeech).toBe(false);
        vadStep(v, SPEECH_START_RMS, 200);
        expect(v.sawSpeech).toBe(true);
    });

    it("never begins speech on a level between the floor and the gate (a television in the next room)", () => {
        const v = newVad(0);
        const out = feed(v, MID, 5_000, 0);
        expect(v.sawSpeech).toBe(false);
        expect(worthSending(v, out.t)).toBe(false);
    });

    it("carries speech already begun over a level between the floor and the gate", () => {
        const v = newVad(0);
        let t = feed(v, LOUD, 500, 0).t;
        t = feed(v, MID, 2_000, t).t;
        expect(v.sawSpeech).toBe(true);
        expect(v.silenceStart).toBe(0);
    });
});

describe("where a chunk is cut", () => {
    it("at a pause of SILENCE_MS after speech, and not at a shorter one", () => {
        const v = newVad(0);
        let t = feed(v, LOUD, 1_000, 0).t;
        const short = feed(v, QUIET, SILENCE_MS - 2 * FRAME_MS, t);
        expect(short.cutAt).toBeNull();
        t = feed(v, LOUD, 300, short.t).t; // speech again: the pause starts over
        const out = feed(v, QUIET, SILENCE_MS + 2 * FRAME_MS, t);
        expect(out.cutAt).not.toBeNull();
        expect(out.cutAt! - t).toBeGreaterThanOrEqual(SILENCE_MS);
        expect(worthSending(v, out.cutAt!)).toBe(true);
    });

    it("at a short pause once the chunk is past SOFT_SEGMENT_MS, so only the last chunk waits after the person stops", () => {
        const v = newVad(0);
        let t = feed(v, LOUD, SOFT_SEGMENT_MS - 1_000, 0).t;
        const early = feed(v, QUIET, SOFT_PAUSE_MS + FRAME_MS, t);
        expect(early.cutAt, "a short pause in a young chunk is not a cut").toBeNull();
        t = feed(v, LOUD, 1_500, early.t).t;
        expect(t).toBeGreaterThan(SOFT_SEGMENT_MS);
        const late = feed(v, QUIET, SOFT_PAUSE_MS + 2 * FRAME_MS, t);
        expect(late.cutAt).not.toBeNull();
        expect(late.cutAt! - t).toBeLessThan(SILENCE_MS);
    });

    it("at MAX_SEGMENT_MS in unbroken speech, and with no speech at all", () => {
        const v = newVad(0);
        const out = feed(v, LOUD, MAX_SEGMENT_MS + 1_000, 0);
        expect(out.cutAt).toBeGreaterThanOrEqual(MAX_SEGMENT_MS);
        const noise = newVad(0);
        const nothing = feed(noise, QUIET, MAX_SEGMENT_MS + 1_000, 0);
        expect(nothing.cutAt).toBeGreaterThanOrEqual(MAX_SEGMENT_MS);
        expect(worthSending(noise, nothing.cutAt!)).toBe(false);
    });

    it("drops a blip that held speech for less than MIN_SEGMENT_MS", () => {
        const v = newVad(0);
        vadStep(v, LOUD, 100);
        expect(v.sawSpeech).toBe(true);
        expect(worthSending(v, 200)).toBe(false);
    });
});

describe("the order of what chunks said", () => {
    const deferred = () => {
        let resolve!: (t: string | null) => void;
        let reject!: (e: unknown) => void;
        const promise = new Promise<string | null>((res, rej) => ((resolve = res), (reject = rej)));
        return { promise, resolve, reject };
    };

    it("applies the text in the order it was spoken whichever answer comes first, each once", async () => {
        const ordered = createOrdered();
        const [a, b, c] = [deferred(), deferred(), deferred()];
        const said: string[] = [];
        const turns = [a, b, c].map((d) => ordered.submit(d.promise, (t) => said.push(t)));
        c.resolve("three");
        b.resolve("two");
        await Promise.resolve();
        expect(said, "nothing is applied before the first chunk is answered").toEqual([]);
        a.resolve("one");
        await Promise.all(turns);
        expect(said).toEqual(["one", "two", "three"]);
        expect(said.join(" ")).toBe("one two three");
    });

    it("passes over a chunk that failed or said nothing and still applies the ones after it", async () => {
        const ordered = createOrdered();
        const said: string[] = [];
        const [a, b, c] = [deferred(), deferred(), deferred()];
        const turns = [a, b, c].map((d) => ordered.submit(d.promise, (t) => said.push(t)));
        a.reject(new Error("network"));
        b.resolve("");
        c.resolve("last");
        await Promise.all(turns);
        expect(said).toEqual(["last"]);
    });

    it("goes on to the chunks after one whose text could not be applied", async () => {
        const ordered = createOrdered();
        const said: string[] = [];
        await ordered.submit(Promise.resolve("a"), () => {
            throw new Error("pane gone");
        });
        await ordered.submit(Promise.resolve("b"), (t) => said.push(t));
        expect(said).toEqual(["b"]);
    });

    it("joins with one space and never doubles or loses a boundary", () => {
        expect(joinText("", "hello")).toBe("hello");
        expect(joinText("hello ", " world")).toBe("hello world");
        expect(joinText("hello  ", "")).toBe("hello");
        expect(["one", "two", "three"].reduce(joinText, "")).toBe("one two three");
    });
});

describe("the [perf] voice line", () => {
    it("says what the wait after the stop click was made of, once, when the last chunk is in the composer", () => {
        const clock = createDictationClock();
        const first = clock.chunkReady(1_000, 6_000, 20_000);
        clock.chunkAnswered(first, 1_900, 700);
        clock.chunkApplied(first, 1_905);
        const last = clock.chunkReady(10_200, 4_000, 14_000);
        clock.stopped(10_000);
        expect(clock.line()).toBeNull(); // the last chunk is not in yet
        clock.chunkAnswered(last, 11_000, 650);
        clock.chunkApplied(last, 11_010);
        const line = clock.line()!;
        expect(line).toContain("[perf] voice chunks=2 audio=10.0s bytes=34000");
        expect(line).toContain("stop-to-text=1010ms (encode=200ms post=800ms engine=650ms apply=10ms)");
        expect(clock.line(), "once").toBeNull();
    });

    it("says nothing for a dictation that was never stopped or sent nothing", () => {
        const clock = createDictationClock();
        expect(clock.line()).toBeNull();
        clock.stopped(1_000);
        expect(clock.line()).toBeNull();
    });
});

describe('"send it" at the end of what was said', () => {
    it("is a command when it stands as a sentence of its own, and is taken out of the text", () => {
        expect(splitSendIt("Send it.")).toEqual({ text: "", send: true });
        expect(splitSendIt("  send it  ")).toEqual({ text: "", send: true });
        expect(splitSendIt("Send it!")).toEqual({ text: "", send: true });
        expect(splitSendIt("Fix the login bug. Send it.")).toEqual({ text: "Fix the login bug.", send: true });
        expect(splitSendIt("Is it ready? SEND IT")).toEqual({ text: "Is it ready?", send: true });
        expect(splitSendIt('He said "stop." Send it.')).toEqual({ text: 'He said "stop."', send: true });
    });

    it("takes the phrase the person chose, whatever its case or spacing, and nothing else", () => {
        expect(splitSendIt("Fix it. Over and out.", "over  and out")).toEqual({ text: "Fix it.", send: true });
        expect(splitSendIt("Fix it. Over and out.", "Over and out.")).toEqual({ text: "Fix it.", send: true });
        expect(splitSendIt("Fix it. Send it.", "over and out")).toEqual({ text: "Fix it. Send it.", send: false });
        // Characters that mean something in a pattern are only characters here.
        expect(splitSendIt("Done. Go (now)", "go (now)")).toEqual({ text: "Done.", send: true });
        expect(splitSendIt("Done. Gonow", "go (now)")).toEqual({ text: "Done. Gonow", send: false });
        expect(splitSendIt("Send it.", "  ")).toEqual({ text: "Send it.", send: false });
    });

    it("stays words when it is part of a sentence", () => {
        for (const said of [
            "Tell it to send it",
            "Fix the bug, send it",
            "Fix the bug and send it.",
            "Please send it to the team.",
            "Send it back to the server.",
            "I will resend it",
            "Fix the bug",
            "",
        ]) {
            expect(splitSendIt(said), said).toEqual({ text: said, send: false });
        }
    });
});
