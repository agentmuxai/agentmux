// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { monthBefore, monthlyReport } from "../report.mjs";
import { buildReport, renderMarkdown, seconds, size, spread } from "./report.mjs";
import { summarize } from "./stats.mjs";
import { summarizeRuns, writeRun } from "./results.mjs";
import { sampleRun } from "./testdata.mjs";

const MB = 1024 * 1024;
const PRODUCTS = [
    { id: "agentmux", name: "AgentMux", include: "measure", terms: { status: "allowed" }, publish: false },
    { id: "rival", name: "Rival", include: "measure", terms: { status: "allowed" }, publish: false },
    { id: "chatonly", name: "Chat Only", include: "load-and-idle-only", terms: { status: "allowed" }, publish: false },
    { id: "barred", name: "Barred", include: "measure", terms: { status: "restricted" }, publish: false },
];

let n = 0;
/** A product's runs for one host and month: `launch` gives each launch kind's T2 values, `mem` the S0 median values (in MB). */
function runs({ id = "agentmux", host = "win-test", month = "2026-12", version = "1.0.0", cold = [], warm = [], mem = [], invalid = 0, t1 = 900 }) {
    const base = (over) => sampleRun({ runId: `r${++n}`, startedAt: `${month}-07T10:00:00.000Z`, host: { ...sampleRun().host, id: host }, product: { ...sampleRun().product, id, client: id, version, versionAtEnd: version }, ...over });
    return [
        ...cold.map((t2) => base({ kind: "cold", markers: { t1Ms: t1, t2Ms: t2, t3Ms: t2 + 300, t4Ms: t2 + 1000 } })),
        ...warm.map((t2) => base({ kind: "warm", markers: { t1Ms: t1, t2Ms: t2, t3Ms: t2 + 300, t4Ms: t2 + 1000 } })),
        ...mem.map((mb) => base({ kind: "memory", markers: {}, states: { S0: { samples: [mb * MB, mb * MB + MB, mb * MB - MB], processCount: 9 } } })),
        ...Array.from({ length: invalid }, () => base({ kind: "cold", valid: false, invalidReasons: ["x"], markers: { t1Ms: 1, t2Ms: 1, t3Ms: 1, t4Ms: 1 } })),
    ];
}
const summary = (all, month = "2026-12") => summarizeRuns(all, month);

describe("formatting", () => {
    it("writes seconds, sizes and spreads, and a dash for nothing", () => {
        expect(seconds(1234)).toBe("1.23 s");
        expect(seconds(12345)).toBe("12.3 s");
        expect(seconds(null)).toBe("—");
        expect(size(300 * MB)).toBe("300 MB");
        expect(size(2.5 * 1024 * MB)).toBe("2.50 GB");
        expect(spread(summarize([1000, 1200, 1100]), seconds)).toBe("1.10 s (1.00 s–1.20 s)");
        expect(spread(summarize([1000]), seconds)).toBe("1.00 s");
        expect(spread(summarize([]), seconds)).toBe("—");
    });
});

describe("the claims", () => {
    const month = (a, b) => buildReport({ month: "2026-12", summaries: [summary([...runs({ cold: a }), ...runs({ id: "rival", cold: b })])], products: PRODUCTS });
    it("writes a difference only when the ranges do not overlap and the medians differ enough", () => {
        const r = month([1000, 1010, 1020, 1030, 1040], [2000, 2010, 2020, 2030, 2040]);
        const claim = r.platforms[0].claims.find((c) => c.metric === "Cold start, first content");
        expect(claim.verdict).toBe("lower");
        expect(claim.text).toMatch(/AgentMux is faster than Rival: 1\.02 s against 2\.02 s \(1\.98×\)/);
        const close = month([1000, 1100, 1200], [1050, 1150, 1250]).platforms[0].claims.find((c) => c.metric === "Cold start, first content");
        expect(close.verdict).toBe("no-difference-beyond-spread");
        expect(close.text).toMatch(/no difference beyond the spread between AgentMux and Rival/);
    });
    it("flags it when AgentMux is the one that is behind", () => {
        const r = month([3000, 3010, 3020], [1000, 1010, 1020]);
        expect(r.platforms[0].claims.find((c) => c.metric === "Cold start, first content").text).toMatch(/slower than Rival/);
        expect(r.flags.some((f) => f.level === "attention" && /AgentMux is behind Rival on cold start, first content/.test(f.text))).toBe(true);
    });
    it("compares a command-line agent only with its own kind, and a load-and-idle product only on what it measures", () => {
        const cli = runs({ id: "rival", cold: [100, 101, 102] }).map((r) => ({ ...r, product: { ...r.product, kind: "cli" } }));
        const r = buildReport({ month: "2026-12", summaries: [summary([...runs({ cold: [5000, 5010, 5020] }), ...cli])], products: PRODUCTS });
        expect(r.platforms[0].claims).toEqual([]);
        expect(r.platforms[0].kinds.map((k) => k.kind)).toEqual(["desktop", "cli"]);
        const idle = buildReport({ month: "2026-12", summaries: [summary([...runs({ cold: [1000, 1010, 1020] }), ...runs({ id: "chatonly", cold: [3000, 3010, 3020] })])], products: PRODUCTS });
        expect(idle.platforms[0].claims.map((c) => c.metric)).toEqual(["Cold start, first window", "Cold start, first content"].filter((m) => idle.platforms[0].claims.some((c) => c.metric === m)));
        expect(idle.platforms[0].claims.some((c) => /agent ready/.test(c.metric))).toBe(false);
    });
    it("says what ran on the mock model with a dagger, but not S0", () => {
        const mem = (id, mb) => runs({ id, mem: [mb, mb + 1, mb + 2] }).map((r) => ({ ...r, states: { S0: r.states.S0, S1: r.states.S0 } }));
        const r = buildReport({ month: "2026-12", summaries: [summary([...mem("agentmux", 300), ...mem("rival", 900)])], products: PRODUCTS });
        const texts = r.platforms[0].claims.map((c) => c.text);
        expect(texts.find((t) => /Memory S0/.test(t))).not.toMatch(/†/);
        expect(texts.find((t) => /Memory S1/.test(t))).toMatch(/†$/);
    });
});

describe("the trend and the flags", () => {
    const cur = (cold, over = {}) => summary(runs({ cold, ...over }));
    const prev = (cold, over = {}) => summary(runs({ cold, month: "2026-11", ...over }), "2026-11");
    it("marks a clear rise of AgentMux's own numbers as a regression to look at, and a flat number as no change", () => {
        const r = buildReport({ month: "2026-12", previousMonth: "2026-11", summaries: [cur([2000, 2010, 2020])], previous: [prev([1000, 1010, 1020])], products: PRODUCTS });
        const row = r.platforms[0].trend.find((t) => t.metric === "Cold start, first content");
        expect(row).toMatchObject({ was: "1.01 s", now: "2.01 s", change: "up" });
        expect(r.flags.some((f) => f.level === "attention" && /rose from 1\.01 s to 2\.01 s/.test(f.text) && /a regression/.test(f.text))).toBe(true);
        const flat = buildReport({ month: "2026-12", previousMonth: "2026-11", summaries: [cur([1000, 1010, 1020])], previous: [prev([1005, 1015, 1025])], products: PRODUCTS });
        expect(flat.platforms[0].trend.every((t) => t.change === "no change beyond the spread")).toBe(true);
        expect(flat.flags.filter((f) => f.level === "attention")).toEqual([]);
    });
    it("compares no memory number with a month that measured another one, and pools none within a month", () => {
        const measured = (month, metric, mb, day = "07") => runs({ month, mem: [mb, mb + 1, mb + 2] }).map((r) => ({ ...r, metric, startedAt: `${month}-${day}T10:00:00.000Z` }));
        const r = buildReport({ month: "2026-12", previousMonth: "2026-11", summaries: [summary(measured("2026-12", "private_bytes", 900))], previous: [summary(measured("2026-11", "private_working_set", 300), "2026-11")], products: PRODUCTS });
        expect(r.platforms[0].trend.filter((t) => /Memory/.test(t.metric))).toEqual([]);
        expect(r.flags.some((f) => /memory is not compared with last month, which measured private_working_set/.test(f.text))).toBe(true);
        expect(r.flags.filter((f) => f.level === "attention")).toEqual([]);
        const mixed = summary([...measured("2026-12", "private_working_set", 300, "05"), ...measured("2026-12", "private_bytes", 900)]).products.agentmux;
        expect(mixed.memoryMetric).toBe("private_bytes");
        expect(mixed.memory.S0.median).toMatchObject({ n: 3, median: 901 * MB });
    });
    it("names the third marker by its rule, says the rule, and pools no third marker across rules", () => {
        const under = (rule, warm, day) => runs({ warm: [warm] }).map((r) => ({ ...r, ...(rule ? { t3Rule: rule } : {}), startedAt: `2026-12-${day}T10:00:00.000Z` }));
        const s = summary([...under(null, 1000, "05"), ...under("start-screen-complete", 5000, "07")]);
        expect(s.products.agentmux.t3Rule).toBe("start-screen-complete");
        expect(s.products.agentmux.markers.warm.t3Ms).toMatchObject({ n: 1, median: 5300 });
        expect(s.products.agentmux.markers.warm.t2Ms).toMatchObject({ n: 2 });
        const text = renderMarkdown(buildReport({ month: "2026-12", summaries: [s], products: PRODUCTS }));
        expect(text).toContain("| T3 start screen complete |");
        expect(text).toContain("T3 start screen complete: the earliest moment");
    });
    it("notes a competitor's rise as information and a new version or product too", () => {
        const r = buildReport({ month: "2026-12", previousMonth: "2026-11", summaries: [summary([...runs({ cold: [1000, 1010, 1020] }), ...runs({ id: "rival", cold: [4000, 4010, 4020], version: "2.0.0" })])], previous: [summary(runs({ id: "rival", month: "2026-11", cold: [1000, 1010, 1020], version: "1.0.0" }), "2026-11")], products: PRODUCTS });
        expect(r.flags.find((f) => /rival.*rose/.test(f.text)).level).toBe("info");
        expect(r.flags.some((f) => /rival on win-test: version 1\.0\.0 last month, 2\.0\.0 now/.test(f.text))).toBe(true);
    });
    it("flags invalid and too few runs, a product or host that went missing, and a product that may not be run", () => {
        const r = buildReport({
            month: "2026-12",
            previousMonth: "2026-11",
            summaries: [summary([...runs({ cold: [1000, 1010], invalid: 2 }), ...runs({ id: "barred", cold: [1, 2, 3] })])],
            previous: [summary(runs({ id: "rival", month: "2026-11", cold: [1, 2, 3] }), "2026-11"), summary(runs({ host: "mac-test", month: "2026-11", cold: [1, 2, 3] }).map((x) => ({ ...x, host: { ...x.host, os: "macos" } })), "2026-11")],
            products: PRODUCTS,
        });
        const text = r.flags.map((f) => f.text).join("\n");
        expect(text).toMatch(/agentmux on win-test: 2 of 4 runs were invalid/);
        expect(text).toMatch(/only 2 valid cold launches/);
        expect(text).toMatch(/rival on win-test: measured last month, not at all this month/);
        expect(text).toMatch(/mac-test: has results for 2026-11 and none for 2026-12/);
        expect(text).toMatch(/may not be run: barred: its terms restrict benchmarking/);
        expect(r.flags[0].level).toBe("attention");
        const none = buildReport({ month: "2026-12", summaries: [summary(runs({ cold: [1, 2, 3], invalid: 0 }).map((x) => ({ ...x, valid: false, invalidReasons: ["x"] })))], products: PRODUCTS });
        expect(none.flags.some((f) => /none of its 3 runs was valid/.test(f.text))).toBe(true);
    });
});

describe("the Markdown", () => {
    it("has one section per platform and kind, tables with AgentMux first, the dagger notes, and a marked load-only product", () => {
        const all = [...runs({ id: "rival", cold: [2000, 2010, 2020], mem: [800, 801, 802] }), ...runs({ cold: [1000, 1010, 1020], warm: [500, 510, 520], mem: [300, 301, 302] }), ...runs({ id: "chatonly", cold: [3000, 3010, 3020] })];
        const md = renderMarkdown(buildReport({ month: "2026-12", summaries: [summary(all)], products: PRODUCTS }));
        expect(md).toMatch(/^# Competitive benchmark: 2026-12/);
        expect(md).toMatch(/## Windows: win-test, 10\.0\.26100/);
        expect(md).toMatch(/### Desktop apps/);
        const cold = md.slice(md.indexOf("**Load, cold start**"));
        expect(cold.indexOf("| AgentMux")).toBeLessThan(cold.indexOf("| Rival"));
        expect(md).toMatch(/\| Chat Only ‡ \|/);
        expect(md).toMatch(/\| AgentMux \| 1\.0\.0 \| 9\/9 \| 0\.90 s \(0\.90 s–0\.90 s\)/);
        expect(md).toMatch(/Memory S0 \(median, peak\)/);
        expect(md).toMatch(/### What may be said/);
        expect(md).toMatch(/‡ measured on load and idle memory only/);
        expect(md).toMatch(/## Flags\n\n(- |None)/);
    });
});

describe("the monthly report from stored results", () => {
    let root;
    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), "bench-report-"));
    });
    afterEach(() => rmSync(root, { recursive: true, force: true }));
    it("reads the month and the month before, per host, and names the month before across a year", () => {
        expect(monthBefore("2026-01")).toBe("2025-12");
        expect(monthBefore("2026-12")).toBe("2026-11");
        for (const r of [...runs({ cold: [1000, 1010, 1020] }), ...runs({ month: "2026-11", cold: [1000, 1010, 1020] })]) writeRun(root, r);
        const { data, markdown } = monthlyReport(root, "2026-12", PRODUCTS);
        expect(data.platforms).toHaveLength(1);
        expect(data.platforms[0].trend.length).toBeGreaterThan(0);
        expect(markdown).toMatch(/Trend against 2026-11/);
    });
});
