// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it } from "vitest";
import {
    KEPT_ANSWERS,
    SLOW_JSON_LOG_MAX,
    SLOW_JSON_LOG_WINDOW_MS,
    answersBetween,
    createSlowJsonLogger,
    describeSlowJsonContinuations,
    noteJsonAnswer,
    resetJsonAnswersForTests,
} from "./json-continuations";
import type { LongFrame, LongFrameScript } from "./long-frames";

beforeEach(() => resetJsonAnswersForTests());

const json = (over: Partial<LongFrameScript> = {}): LongFrameScript => ({
    startTime: 1000,
    duration: 300,
    invokerType: "resolve-promise",
    invoker: "Response.json.then",
    sourceURL: "http://localhost:5173/assets/index-abc123.js?v=1",
    sourceCharPosition: 4242,
    ...over,
});
const frame = (scripts: LongFrameScript[], over: Partial<LongFrame> = {}): LongFrame => ({ startTime: 990, duration: 340, scripts, ...over });

describe("answersBetween", () => {
    it("gives the requests answered in a span, the earliest first", () => {
        noteJsonAnswer("ipc:b", 1200);
        noteJsonAnswer("ipc:a", 1100);
        noteJsonAnswer("ipc:late", 1400);
        expect(answersBetween(1000, 1300)).toEqual(["ipc:a", "ipc:b"]);
        expect(answersBetween(0, 999)).toEqual([]);
    });

    it("keeps the newest answers and forgets the oldest", () => {
        for (let i = 0; i < KEPT_ANSWERS + 3; i++) noteJsonAnswer(`ipc:${i}`, i);
        const kept = answersBetween(0, KEPT_ANSWERS + 3);
        expect(kept).toHaveLength(KEPT_ANSWERS);
        expect(kept[0]).toBe("ipc:3");
        expect(kept[kept.length - 1]).toBe(`ipc:${KEPT_ANSWERS + 2}`);
    });
});

describe("describeSlowJsonContinuations", () => {
    it("names the request answered inside a slow continuation", () => {
        noteJsonAnswer("service:ObjectService.UpdateObjectMeta", 1000.4);
        noteJsonAnswer("ipc:other_frame", 2000);
        expect(describeSlowJsonContinuations(frame([json()]))).toEqual([
            "slow-json-continuation 300ms request=service:ObjectService.UpdateObjectMeta frame=340ms",
        ]);
    });

    it("takes an answer noted just before the script's rounded start", () => {
        noteJsonAnswer("ipc:browser_panes_set_rects", 998.6);
        expect(describeSlowJsonContinuations(frame([json()]))[0]).toContain("request=ipc:browser_panes_set_rects");
    });

    it("says nothing for a continuation under the limit, or for a script that is not a promise continuation", () => {
        noteJsonAnswer("ipc:quick", 1010);
        expect(describeSlowJsonContinuations(frame([json({ duration: 249 })]))).toEqual([]);
        expect(describeSlowJsonContinuations(frame([json({ invokerType: "event-listener", invoker: "WebSocket.onmessage" })]))).toEqual([]);
        expect(describeSlowJsonContinuations(frame([]))).toEqual([]);
        expect(describeSlowJsonContinuations({ startTime: 0, duration: 400 })).toEqual([]);
    });

    it("writes a Response.json continuation that answered no noted request as unnamed, with where it ran", () => {
        expect(describeSlowJsonContinuations(frame([json({ duration: 412.4 })]))).toEqual([
            "slow-json-continuation 412ms request=unnamed frame=340ms at=index-abc123.js:4242",
        ]);
    });

    it("names the request of another promise continuation that answered one, and leaves the rest alone", () => {
        const other = json({ invoker: "Promise.then" });
        expect(describeSlowJsonContinuations(frame([other]))).toEqual([]);
        noteJsonAnswer("browser:screenshot", 1100);
        expect(describeSlowJsonContinuations(frame([other]))).toEqual(["slow-json-continuation 300ms request=browser:screenshot frame=340ms"]);
    });

    it("counts a request answered several times, names four and counts the rest, and says the forced layout", () => {
        for (const [i, name] of ["ipc:a", "ipc:a", "ipc:a", "ipc:b", "ipc:c", "ipc:d", "ipc:e", "ipc:f"].entries()) noteJsonAnswer(name, 1010 + i);
        expect(describeSlowJsonContinuations(frame([json({ forcedStyleAndLayoutDuration: 180.2 })]))).toEqual([
            "slow-json-continuation 300ms request=ipc:a x3,ipc:b,ipc:c,ipc:d (+2 more) forced-layout=180ms frame=340ms",
        ]);
    });

    it("uses the frame's span on a runtime that does not give the script's start", () => {
        noteJsonAnswer("ipc:in_frame", 1300);
        noteJsonAnswer("ipc:after", 1400);
        expect(describeSlowJsonContinuations(frame([json({ startTime: undefined })]))).toEqual([
            "slow-json-continuation 300ms request=ipc:in_frame frame=340ms",
        ]);
    });

    it("cuts a long request name", () => {
        noteJsonAnswer(`ipc:${"x".repeat(200)}`, 1010);
        expect(describeSlowJsonContinuations(frame([json()]))[0]).toBe(`slow-json-continuation 300ms request=ipc:${"x".repeat(76)} frame=340ms`);
    });
});

describe("createSlowJsonLogger", () => {
    it("writes a [perf] line per slow continuation, at most five in ten seconds, and counts the rest into the next", () => {
        const lines: string[] = [];
        let now = 0;
        const log = createSlowJsonLogger((l) => lines.push(l), () => now);
        noteJsonAnswer("ipc:a", 1010);
        for (let i = 0; i < SLOW_JSON_LOG_MAX + 2; i++) log(frame([json()]));
        expect(lines).toHaveLength(SLOW_JSON_LOG_MAX);
        expect(lines[0]).toBe("[perf] slow-json-continuation 300ms request=ipc:a frame=340ms");
        now = SLOW_JSON_LOG_WINDOW_MS + 1;
        log(frame([json()]));
        expect(lines).toHaveLength(SLOW_JSON_LOG_MAX + 1);
        expect(lines[lines.length - 1]).toBe("[perf] slow-json-continuation 300ms request=ipc:a frame=340ms (+2 slow continuations not logged)");
    });

    it("writes nothing for a frame with no slow continuation", () => {
        const lines: string[] = [];
        const log = createSlowJsonLogger((l) => lines.push(l), () => 0);
        log(frame([json({ duration: 40 })]));
        expect(lines).toEqual([]);
    });
});
