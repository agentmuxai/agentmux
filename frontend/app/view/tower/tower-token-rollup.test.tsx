// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Tower's Tokens section, "Tasks" part: srv's roll-up in words, counts only, nothing priced.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import { apartLines, kindLines, mergedLine, rollupEmpty, stageLines, TokenRollupView, type TokenRollup } from "./tower-token-rollup";

const rollup = (over: Partial<TokenRollup> = {}): TokenRollup => ({
    board: "main",
    range: "30d",
    merged: { tasks: 12, median: 1_400_000, p90: 6_200_000 },
    by_kind: [
        { kind: "build", tasks: 7, median: 2_100_000, p90: 6_200_000 },
        { kind: "spec", tasks: 1, median: 400_000, p90: 400_000 },
    ],
    stages: [
        { name: "progress", total: 9_000_000 },
        { name: "review", total: 3_000_000 },
        { name: "backlog", total: 0 },
    ],
    cache_hit: 0.93,
    not_counted: 2,
    apart: { cancelled: { tasks: 1, total: 80_000 }, failed: { tasks: 0, total: 0 } },
    top: [{ ref: "#48385", title: "Build: Token analysis per Kanban task", total: 7_800_000 }],
    ...over,
});

const empty = (): TokenRollup => ({
    board: "main",
    range: "30d",
    merged: { tasks: 0, median: 0, p90: 0 },
    by_kind: [],
    stages: [],
    cache_hit: null,
    not_counted: 0,
    apart: { cancelled: { tasks: 0, total: 0 }, failed: { tasks: 0, total: 0 } },
    top: [],
});

afterEach(cleanup);

describe("the roll-up in words", () => {
    it("gives tokens per merged task as a median and the 90th percentile", () => {
        expect(mergedLine(rollup())).toBe("12 merged tasks: median 1.4M tokens, 90th percentile 6.2M");
        expect(mergedLine(rollup({ merged: { tasks: 1, median: 5_000, p90: 5_000 } }))).toBe("1 merged task: median 5.0k tokens, 90th percentile 5.0k");
        expect(mergedLine(empty())).toBe("No task has merged in this range.");
    });

    it("lists the kinds with their medians", () => {
        expect(kindLines(rollup()).map((l) => [l.label, l.value])).toEqual([
            ["build", "7 tasks: median 2.1M, 90th 6.2M"],
            ["spec", "1 task: median 400k, 90th 400k"],
        ]);
    });

    it("lists the heaviest stages in the board's words, dropping the empty ones", () => {
        const lines = stageLines(rollup());
        expect(lines.map((l) => [l.label, l.value, l.pct])).toEqual([
            ["In progress", "9.0M", 75],
            ["Review", "3.0M", 25],
        ]);
    });

    it("lists cancelled and failed tasks and the uncounted ones apart", () => {
        expect(apartLines(rollup())).toEqual(["1 task cancelled: 80k tokens, not in the merged figure", "2 tasks have no tokens counted yet"]);
        expect(apartLines(empty())).toEqual([]);
    });

    it("knows an answer with nothing in it", () => {
        expect(rollupEmpty(empty())).toBe(true);
        expect(rollupEmpty(rollup())).toBe(false);
        expect(rollupEmpty(empty() && { ...empty(), apart: { cancelled: { tasks: 1, total: 5 }, failed: { tasks: 0, total: 0 } } })).toBe(false);
    });
});

describe("TokenRollupView", () => {
    it("shows the roll-up, the cache hit rate and the heaviest tasks", () => {
        const { container } = render(() => <TokenRollupView rollup={rollup()} range="30d" onRange={() => {}} />);
        const text = container.textContent ?? "";
        expect(text).toContain("12 merged tasks");
        expect(text).toContain("cache hit 93%");
        expect(text).toContain("#48385 Build: Token analysis per Kanban task");
        expect(text).toContain("Heaviest stages");
    });

    it("says it is reading, then that nothing is counted, never zeros", () => {
        const loading = render(() => <TokenRollupView rollup={null} range="7d" onRange={() => {}} />);
        expect(loading.container.textContent).toContain("Reading the tasks' tokens");
        cleanup();
        const none = render(() => <TokenRollupView rollup={empty()} range="7d" onRange={() => {}} />);
        expect(none.container.textContent).toContain("No tokens counted for this board in this range.");
        expect(none.container.textContent).not.toContain("median");
    });

    it("still names the tasks nothing was counted for, and a partial read, when nothing else is to show", () => {
        const { container } = render(() => <TokenRollupView rollup={{ ...empty(), not_counted: 3, partial: true }} range="all" onRange={() => {}} />);
        expect(container.textContent).toContain("No tokens counted for this board in this range.");
        expect(container.textContent).toContain("3 tasks have no tokens counted yet");
        expect(container.textContent).toContain("The oldest tasks are left out");
        expect(container.textContent).not.toContain("median");
    });

    it("asks for another range", () => {
        const onRange = vi.fn();
        const { getByText } = render(() => <TokenRollupView rollup={rollup()} range="30d" onRange={onRange} />);
        fireEvent.click(getByText("7 days"));
        expect(onRange).toHaveBeenCalledWith("7d");
    });

    it("says when the oldest tasks were left out", () => {
        const { container } = render(() => <TokenRollupView rollup={rollup({ partial: true })} range="all" onRange={() => {}} />);
        expect(container.textContent).toContain("The oldest tasks are left out");
    });

    it("never shows a money figure", () => {
        const { container } = render(() => <TokenRollupView rollup={rollup()} range="all" onRange={() => {}} />);
        expect(container.textContent).not.toMatch(/[$€£]|usd|dollar|price/i);
    });
});
