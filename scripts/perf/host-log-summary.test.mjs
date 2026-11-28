// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { addLine, eventGroup, newBucket, percentile, slowestScript, stat, versionOf } from "./host-log-summary.mjs";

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
});
