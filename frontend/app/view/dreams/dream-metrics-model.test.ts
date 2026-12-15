// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { bytesText, countText, parseMetrics, rowsOf, sortRows, sparkPath, type MetricsAnswer, type MetricsSnapshot } from "./dream-metrics-model";

function snap(agent: string, day: number, over: Partial<MetricsSnapshot> = {}): MetricsSnapshot {
    return {
        agent_id: agent, day, notes: 0, bytes: 0, est_tokens: 0, dup_within: 0, dup_across: 0, stale: 0, refused_ops: 0,
        passes_applied: 0, passes_partly: 0, passes_refused: 0, passes_held: 0, passes_failed: 0, input_tokens: 0,
        output_tokens: 0, taken_at_ms: day * 10, ...over,
    };
}

function answer(snapshots: MetricsSnapshot[], days = 7): MetricsAnswer {
    return { today: 100, days, taken_at_ms: 1000, agents: [{ id: "a", name: "Elm" }, { id: "b", name: "Birch" }], snapshots };
}

describe("parseMetrics", () => {
    it("reads what srv sends and takes a missing or wrong field as zero or empty", () => {
        const a = parseMetrics({ today: 5, days: 7, taken_at_ms: null, agents: [{ id: "a", name: "Elm" }, 3], snapshots: [{ agent_id: "a", day: 5, notes: "x", bytes: 9 }] });
        expect(a.taken_at_ms).toBeNull();
        expect(a.agents).toEqual([{ id: "a", name: "Elm" }]);
        expect(a.snapshots[0]).toMatchObject({ agent_id: "a", day: 5, notes: 0, bytes: 9, stale: 0 });
        expect(parseMetrics({})).toEqual({ today: 0, days: 0, taken_at_ms: null, agents: [], snapshots: [] });
    });
});

describe("rowsOf", () => {
    const a = answer([
        snap("a", 100, { notes: 5, bytes: 500, est_tokens: 125, dup_within: 1, dup_across: 2, stale: 1, refused_ops: 2, passes_applied: 1, passes_failed: 1, input_tokens: 100, output_tokens: 40 }),
        snap("a", 98, { notes: 3, passes_applied: 2, refused_ops: 1, input_tokens: 10, output_tokens: 5 }),
        snap("b", 100, { notes: 2, dup_across: 2, passes_held: 1 }),
    ]);

    it("has one row per agent with a snapshot, by name, with the names srv gave and the id for an unknown one", () => {
        const { agents } = rowsOf({ ...a, agents: [{ id: "a", name: "Elm" }], snapshots: [...a.snapshots, snap("zz", 99)] });
        expect(agents.map((r) => r.name)).toEqual(["b", "Elm", "zz"]);
        expect(rowsOf(a).agents.map((r) => r.name)).toEqual(["Birch", "Elm"]);
    });

    it("takes the newest snapshot for the counts and adds the window's passes, refused operations and tokens", () => {
        const elm = rowsOf(a).agents.find((r) => r.id === "a")!;
        expect(elm.latest?.notes).toBe(5);
        expect(elm.passes).toEqual({ applied: 3, partly: 0, refused: 0, held: 0, failed: 1, total: 4 });
        expect([elm.refusedOps, elm.tokensIn, elm.tokensOut]).toEqual([3, 110, 45]);
    });

    it("draws one value a day, oldest first, with null for a day nothing was taken", () => {
        const elm = rowsOf(a).agents.find((r) => r.id === "a")!;
        // A window of 7 days ending at day 100 starts at 94: snapshots of days 98 and 100 are the fifth and seventh values.
        expect(elm.series.notes).toEqual([null, null, null, null, 3, null, 5]);
    });

    it("makes the swarm the sum of the agents: each one's newest counts, each day's snapshots, all the passes", () => {
        const { swarm } = rowsOf(a);
        expect(swarm.latest?.notes).toBe(7);
        expect(swarm.series.notes[6]).toBe(7);
        expect(swarm.series.duplicates[6]).toBe(5);
        expect(swarm.passes.total).toBe(5);
    });

    it("has no latest and empty series for a window with nothing in it", () => {
        const { swarm, agents } = rowsOf(answer([]));
        expect(agents).toEqual([]);
        expect(swarm.latest).toBeNull();
        expect(swarm.series.notes).toEqual(Array(7).fill(null));
    });

    it("uses the newest snapshot of an agent that was not counted today", () => {
        const { agents } = rowsOf(answer([snap("a", 96, { notes: 4 }), snap("a", 97, { notes: 6 })]));
        expect(agents[0].latest?.notes).toBe(6);
    });
});

describe("sortRows", () => {
    const rows = rowsOf(
        answer([snap("a", 100, { notes: 5, passes_applied: 1 }), snap("b", 100, { notes: 9, passes_applied: 4 }), snap("c", 100, { notes: 5 })])
    ).agents.map((r) => (r.id === "c" ? { ...r, name: "Aspen" } : r));

    it("sorts by name, or by a number biggest first, equal rows by name", () => {
        expect(sortRows(rows, "name", "asc").map((r) => r.name)).toEqual(["Aspen", "Birch", "Elm"]);
        expect(sortRows(rows, "notes", "desc").map((r) => r.name)).toEqual(["Birch", "Aspen", "Elm"]);
        expect(sortRows(rows, "notes", "asc").map((r) => r.name)).toEqual(["Aspen", "Elm", "Birch"]);
        expect(sortRows(rows, "passes", "desc").map((r) => r.name)).toEqual(["Birch", "Elm", "Aspen"]);
    });

    it("leaves the list it was given as it was", () => {
        const before = rows.map((r) => r.name);
        sortRows(rows, "notes", "desc");
        expect(rows.map((r) => r.name)).toEqual(before);
    });
});

describe("sparkPath", () => {
    it("is empty for no values and a flat line in the middle for one value", () => {
        expect(sparkPath([], 60, 10)).toBe("");
        expect(sparkPath([null, null], 60, 10)).toBe("");
        expect(sparkPath([3, 3, 3], 60, 10)).toBe("M0 5L30 5L60 5");
    });

    it("scales to the series' own range, high values up", () => {
        expect(sparkPath([0, 10], 60, 10)).toBe("M0 10L60 0");
    });

    it("breaks the line at a day with no value", () => {
        expect(sparkPath([0, null, 10], 60, 10)).toBe("M0 10M60 0");
    });
});

describe("text", () => {
    it("writes bytes and counts short", () => {
        expect(bytesText(512)).toBe("512 B");
        expect(bytesText(2048)).toBe("2.0 KB");
        expect(bytesText(3 * 1024 * 1024)).toBe("3.0 MB");
        expect(countText(9_999)).toBe("9999");
        expect(countText(12_345)).toBe("12.3k");
        expect(countText(3_000_000)).toBe("3.0M");
        expect(countText(999_999)).toBe("1.0M");
    });
});
