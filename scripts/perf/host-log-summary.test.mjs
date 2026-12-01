// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
    addLine,
    decodeLine,
    eventGroup,
    maxOf,
    newBucket,
    percentile,
    slowestScript,
    splitFrameNotes,
    stat,
    summarize,
    versionOf,
} from "./host-log-summary.mjs";

const read = (...lines) => {
    const bucket = newBucket();
    const blocks = new Map();
    const scripts = new Map();
    for (const line of lines) addLine(bucket, line, blocks, scripts);
    return { bucket, blocks, scripts };
};

describe("host-log-summary", () => {
    it("reads a slow-flush line with its counts and the lines it hid", () => {
        const { bucket, blocks } = read(
            "2026-11-28 [console.warn] [perf] slow-flush block=7b494fd0 10634ms more=1 msgs=40 kept=10 nodes=900 updates=3 chunks=12 shell=0 (+3 slow flushes not logged)"
        );
        expect(stat(bucket, "flush.ms")).toBe("1/10634/10634");
        expect(bucket.values.get("flush.msgs")).toEqual([40]);
        expect(bucket.values.get("flush.chunks")).toEqual([12]);
        expect(bucket.counts.get("flush.notLogged")).toBe(3);
        expect(blocks.get("7b494fd0")).toEqual({ n: 1, worst: 10634, totalMs: 10634 });
    });

    it("splits a slow interaction into input delay, processing and presentation, by event group", () => {
        const { bucket } = read(
            "[perf] slow-interaction keydown 520ms (input delay 480ms, processing 20ms, presentation 20ms) window=w block=ab12cd34 view=agent target=textarea",
            "[perf] slow-interaction pointerdown 100ms (input delay 8ms, processing 60ms, presentation 32ms) window=w block=- view=- target=div"
        );
        expect(stat(bucket, "keydown.delay")).toBe("1/480/480");
        expect(stat(bucket, "keydown.processing")).toBe("1/20/20");
        expect(stat(bucket, "pointer.presentation")).toBe("1/32/32");
        expect(eventGroup("wheel")).toBe("wheel");
        expect(eventGroup("keyup")).toBe("keyup");
    });

    it("names the slowest script of a long frame without its time or position, and counts rAF callbacks", () => {
        const line =
            "[perf] long-frame 800ms (blocking 700ms): scripts 790ms, render 5ms; 780ms user-callback FrameRequestCallback OWe @ index-abc.js:1234 (forced layout 3ms); 10ms event-listener foo @ index-abc.js:5";
        const { bucket, scripts } = read(line);
        expect(slowestScript(line.split("long-frame 800ms (blocking 700ms):")[1])).toBe(
            "user-callback FrameRequestCallback OWe @ index-abc.js"
        );
        expect(stat(bucket, "frame.raf.ms")).toBe("1/800/800");
        expect([...scripts.keys()]).toEqual(["user-callback FrameRequestCallback OWe @ index-abc.js"]);
    });

    it("counts frame samples under their gesture, and older lines without one under all", () => {
        const { bucket } = read(
            "[perf] frame-sample window=w block=ab12cd34 view=agent gesture=scroll period=300s frames=900 over17=40 over33=12 over50=5 worst=640ms",
            "[perf] frame-sample window=w block=ab12cd34 view=agent period=300s frames=100 over17=4 over33=1 over50=0 worst=50ms"
        );
        expect(bucket.counts.get("sample.over50")).toBe(5);
        expect(bucket.counts.get("sample.scroll.over50")).toBe(5);
        expect(bucket.counts.get("sample.scroll.frames")).toBe(900);
        expect(bucket.counts.get("sample.lines")).toBe(2);
        expect(bucket.counts.get("sample.key.lines")).toBeUndefined();
    });

    it("takes the version from the path and the nearest-rank percentile of a list", () => {
        expect(versionOf("C:\\x\\versions\\0.60.45\\logs\\agentmux-host-v0.60.45.log.2026-11-28")).toBe("0.60.45");
        expect(percentile([1, 2, 3, 4, 100], 0.95)).toBe(100);
        expect(percentile([], 0.95)).toBe(0);
    });

    it("ignores lines that are not perf lines", () => {
        const { bucket } = read("INFO something else", "[perf] unknown-tag 12ms");
        expect(bucket.values.size).toBe(0);
        expect(bucket.counts.size).toBe(0);
    });

    it("takes the text and the day from a JSON host record, and uses a plain line as it is", () => {
        const msg = "[fe] [perf] slow-flush block=7b494fd0 420ms";
        const rec = JSON.stringify({ timestamp: "2026-11-28T20:10:01.123Z", level: "WARN", fields: { message: msg }, threadId: "ThreadId(12)" });
        expect(decodeLine(rec)).toEqual({ text: msg, day: "2026-11-28" });
        expect(decodeLine("plain [perf] line")).toEqual({ text: "plain [perf] line", day: undefined });
        expect(decodeLine("{not json [perf]")).toEqual({ text: "{not json [perf]", day: undefined });
    });

    it("gives the same result for a JSON record as for the plain line, and keeps a script's name free of the record's fields", async () => {
        const dir = mkdtempSync(join(tmpdir(), "hls-"));
        const frame = "[perf] long-frame 800ms (blocking 700ms): scripts 790ms, render 5ms; 780ms user-callback FrameRequestCallback OWe @ index-abc.js:1234";
        const rec = (i) => JSON.stringify({ timestamp: "2026-11-28T20:10:0" + i + "Z", level: "WARN", fields: { message: "[console.warn] " + frame }, threadId: "ThreadId(" + (10 + i) + ")" });
        const json = join(dir, "agentmux-host-v0.60.45.log");
        const plain = join(dir, "agentmux-host-v0.60.46.log.2026-11-28");
        writeFileSync(json, [rec(1), rec(2)].join("\n"));
        writeFileSync(plain, ["[console.warn] " + frame, "[console.warn] " + frame].join("\n"));
        const v = await summarize([json, plain]);
        for (const ver of ["0.60.45", "0.60.46"]) {
            expect(stat(v.get(ver).total, "frame.ms")).toBe("2/800/800");
            expect([...v.get(ver).scripts.keys()]).toEqual(["user-callback FrameRequestCallback OWe @ index-abc.js"]);
        }
        expect([...v.get("0.60.45").days.keys()]).toEqual(["2026-11-28"]);
    });

    it("finds the maximum of a very long list without overflowing the call stack", () => {
        const list = Array.from({ length: 300_000 }, (_, i) => i);
        expect(maxOf(list)).toBe(299_999);
        const bucket = newBucket();
        bucket.values.set("flush.ms", list);
        expect(stat(bucket, "flush.ms")).toBe("300000/284999/299999");
    });
    it("takes the page-state and not-logged notes off a long-frame line before it names the slowest script", () => {
        const notes = " [window not focused] (+3 long frames not logged)";
        expect(splitFrameNotes("scripts 90ms; 90ms event-listener onclick W @ web.js:12251" + notes)).toEqual({
            body: "scripts 90ms; 90ms event-listener onclick W @ web.js:12251",
            notLogged: 3,
            state: "window not focused",
        });
        expect(splitFrameNotes("scripts 9ms; 9ms a b @ c.js:1 [page hidden]").state).toBe("page hidden");
        expect(splitFrameNotes("scripts 9ms; 9ms a b @ c.js:1")).toEqual({ body: "scripts 9ms; 9ms a b @ c.js:1", notLogged: 0, state: "" });
        const one = " scripts 300ms; 300ms event-listener onclick W @ web.js:12251 (forced layout 250ms)";
        expect(slowestScript(one + notes)).toBe("event-listener onclick W @ web.js");
        expect(slowestScript(one)).toBe("event-listener onclick W @ web.js");
    });
});
