// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { type ChartTick, createStallWatch, STALL_LOG_MS, stallReasons } from "./sysinfo-stall";

const healthy: ChartTick = {
    resizing: false,
    paused: false,
    visible: true,
    loading: false,
    pageVisible: "visible",
    sampleAgeMs: 900,
};

function watch() {
    const lines: string[] = [];
    let t = 0;
    const feed = createStallWatch((l) => lines.push(l), () => t);
    return {
        lines,
        /** One tick a second, for `secs` seconds, in the given state. */
        run(secs: number, tick: Partial<ChartTick>) {
            for (let i = 0; i < secs; i++) {
                t += 1000;
                feed({ ...healthy, ...tick });
            }
        },
    };
}

describe("stallReasons", () => {
    it("names nothing for a chart that is drawing", () => {
        expect(stallReasons(healthy)).toEqual([]);
    });

    it("names each thing that holds a shown chart back", () => {
        expect(stallReasons({ ...healthy, resizing: true })).toEqual(["resizing"]);
        expect(stallReasons({ ...healthy, loading: true })).toEqual(["loading"]);
        expect(stallReasons({ ...healthy, sampleAgeMs: STALL_LOG_MS + 1 })).toEqual(["no-samples"]);
        expect(stallReasons({ ...healthy, resizing: true, loading: true })).toEqual(["resizing", "loading"]);
    });

    it("counts a hidden or paused pane as idle, not stalled", () => {
        expect(stallReasons({ ...healthy, visible: false, resizing: true, sampleAgeMs: 99_000 })).toEqual([]);
        expect(stallReasons({ ...healthy, paused: true, loading: true })).toEqual([]);
    });

    it("does not call a chart that has had no sample yet stalled for that", () => {
        expect(stallReasons({ ...healthy, sampleAgeMs: null })).toEqual([]);
    });
});

describe("createStallWatch", () => {
    it("writes nothing for a hold shorter than the limit", () => {
        const w = watch();
        w.run(9, { resizing: true });
        w.run(5, {});
        expect(w.lines).toEqual([]);
    });

    it("writes one line with the state when the hold reaches the limit, and none while it goes on", () => {
        const w = watch();
        w.run(30, { loading: true, pageVisible: "hidden" });
        expect(w.lines).toHaveLength(1);
        expect(w.lines[0]).toContain("[sysinfo] chart held back for 10s: loading");
        expect(w.lines[0]).toContain("loading=true");
        expect(w.lines[0]).toContain("page=hidden");
    });

    it("writes one line when it recovers, with how long it lasted", () => {
        const w = watch();
        w.run(12, { resizing: true });
        w.run(3, {});
        expect(w.lines).toHaveLength(2);
        expect(w.lines[1]).toBe("[sysinfo] chart drawing again after 12s");
        w.run(20, {});
        expect(w.lines).toHaveLength(2);
    });

    it("starts a new stall after a recovery", () => {
        const w = watch();
        w.run(11, { resizing: true });
        w.run(1, {});
        w.run(11, { sampleAgeMs: 20_000 });
        expect(w.lines).toHaveLength(3);
        expect(w.lines[2]).toContain("no-samples");
    });

    it("counts a sample outage from its last sample, so it is named at 10 s, not 20 s", () => {
        const w = watch();
        // The age grows with the clock: 1 s at the first tick of the outage, as the page's own timer sees it.
        for (let age = 1; age <= 30; age++) w.run(1, { sampleAgeMs: age * 1000 });
        expect(w.lines).toHaveLength(1);
        expect(w.lines[0]).toContain("held back for 10s: no-samples");
        expect(w.lines[0]).toContain("sample-age=11s");
    });

    it("names a 16 s-old sample outage that recovers, once, with its length", () => {
        const w = watch();
        for (let age = 1; age <= 16; age++) w.run(1, { sampleAgeMs: age * 1000 });
        w.run(1, { sampleAgeMs: 900 });
        expect(w.lines).toHaveLength(2);
        expect(w.lines[0]).toContain("no-samples");
        expect(w.lines[1]).toBe("[sysinfo] chart drawing again after 16s");
    });

    it("does not call the time a pane was hidden a sample outage when it is shown again", () => {
        const w = watch();
        w.run(2, {});
        // Hidden for 60 s: no samples are taken, so their age grows.
        for (let age = 3; age <= 62; age++) w.run(1, { visible: false, sampleAgeMs: age * 1000 });
        w.run(1, { sampleAgeMs: 63_000 });
        w.run(1, { sampleAgeMs: 900 });
        w.run(5, {});
        expect(w.lines).toEqual([]);
    });

    it("does not carry a stall across a pause", () => {
        const w = watch();
        w.run(8, { loading: true });
        w.run(5, { paused: true });
        w.run(8, { loading: true });
        expect(w.lines).toEqual([]);
    });

    it("says no sample yet as none", () => {
        const w = watch();
        w.run(11, { resizing: true, sampleAgeMs: null });
        expect(w.lines[0]).toContain("sample-age=none");
    });
});
