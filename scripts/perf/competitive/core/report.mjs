// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The monthly report: one table per platform and product kind (load, memory, growth), the sentences the claim rule allows,
// the trend against the previous month, and the flags that need a person's eye. Pure functions of the monthly summaries and
// the products file; `report.mjs` at the top of the harness reads the stored results and writes the Markdown.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 9.

import { refusal } from "./config.mjs";
import { CLAIM_MIN_PCT, compare } from "./stats.mjs";

/** Fewer valid runs of a kind than this is flagged: the range of so few says little. */
export const MIN_VALID_RUNS = 3;

const OS_NAMES = { windows: "Windows", macos: "macOS", linux: "Linux" };
const OS_ORDER = ["windows", "macos", "linux"];
const KIND_NAMES = { desktop: "Desktop apps", cli: "Command-line agents" };
const MARKER_NAMES = { t1Ms: "T1 first window", t2Ms: "T2 first content", t3Ms: "T3 first echoed input", t4Ms: "T4 agent ready" };
const STATE_ORDER = ["S0", "S1", "S5", "SW"];
const START_SCREEN_RULE = "the earliest moment from which the window looked as it did at the end of at least 30 s of watching, leaving out the parts that move by themselves (a graph, a counter, a cursor). Nothing is typed, so it says when the start screen was drawn, not that it took input.";
const MB = 1024 * 1024;

/** The numbers the report compares, trends and flags: where to find each in a product's summary. */
export const HEADLINES = [
    { id: "cold-t1", label: "Cold start, first window", unit: "ms", pick: (p) => p.markers?.cold?.t1Ms },
    { id: "cold-t2", label: "Cold start, first content", unit: "ms", pick: (p) => p.markers?.cold?.t2Ms },
    { id: "cold-t4", label: "Cold start, agent ready", unit: "ms", pick: (p) => p.markers?.cold?.t4Ms },
    { id: "warm-t2", label: "Warm start, first content", unit: "ms", pick: (p) => p.markers?.warm?.t2Ms },
    { id: "warm-t4", label: "Warm start, agent ready", unit: "ms", pick: (p) => p.markers?.warm?.t4Ms },
    ...STATE_ORDER.map((s) => ({ id: `mem-${s}`, label: `Memory ${s}`, unit: "bytes", pick: (p) => p.memory?.[s]?.median })),
    { id: "growth", label: "Memory growth per minute", unit: "bytes/min", pick: (p) => p.growth?.slopeBytesPerMin },
];

/** A duration in milliseconds as seconds. */
export function seconds(ms) {
    if (ms == null || !Number.isFinite(ms)) return "—";
    const s = ms / 1000;
    return `${s < 10 ? s.toFixed(2) : s.toFixed(1)} s`;
}

/** A size in bytes as MB, or GB from 1 GB. */
export function size(bytes) {
    if (bytes == null || !Number.isFinite(bytes)) return "—";
    const mb = bytes / MB;
    return Math.abs(mb) >= 1024 ? `${(mb / 1024).toFixed(2)} GB` : `${mb.toFixed(Math.abs(mb) < 10 ? 1 : 0)} MB`;
}

const formatOf = (unit) => (unit === "ms" ? seconds : unit === "bytes/min" ? (v) => `${size(v)}/min` : size);

/** `median (low–high)` of a `summarize` result, or a dash with no runs. */
export function spread(s, fmt) {
    if (!s || !s.n) return "—";
    return s.n === 1 ? fmt(s.median) : `${fmt(s.median)} (${fmt(s.min)}–${fmt(s.max)})`;
}

const byName = (a, b) => (a === "agentmux" ? -1 : b === "agentmux" ? 1 : a.localeCompare(b));
/** A difference given as a percent of the smaller number (the claim rule's measure) as how many times the larger is the smaller: 35 gives "1.35×". */
const times = (pct) => `${(1 + Math.abs(pct) / 100).toFixed(2)}×`;

/**
 * Everything the report says, as data.
 * `summaries`: this month's host summaries; `previous`: last month's (may be empty); `products`: the products file's entries.
 * A product whose terms refuse a run is left out of the claims whatever the summaries hold, and flagged.
 */
export function buildReport({ month, previousMonth = null, summaries, previous = [], products = [] }) {
    const config = new Map(products.map((p) => [p.id, p]));
    const flags = [];
    const flag = (level, text) => flags.push({ level, text });
    const prevOf = (host) => previous.find((s) => s.host.id === host);

    const platforms = [];
    for (const os of OS_ORDER) {
        for (const s of summaries.filter((x) => x.host.os === os).sort((a, b) => a.host.id.localeCompare(b.host.id))) {
            const entries = Object.entries(s.products).sort(([a], [b]) => byName(a, b));
            const prev = prevOf(s.host.id);
            const kinds = [];
            for (const kind of ["desktop", "cli"]) {
                const rows = entries.filter(([, p]) => p.kind === kind);
                if (rows.length) kinds.push({ kind, rows: rows.map(([id, p]) => ({ id, name: config.get(id)?.name ?? id, include: config.get(id)?.include ?? "measure", ...p })) });
            }
            platforms.push({ host: s.host, kinds, claims: claimsFor(s, config, flag), trend: trendFor(s, prev, config, flag) });
            checkRuns(s, flag);
            if (prev) for (const id of Object.keys(prev.products)) if (!(id in s.products)) flag("attention", `${id} on ${s.host.id}: measured last month, not at all this month`);
        }
    }
    for (const prev of previous) if (!summaries.some((s) => s.host.id === prev.host.id)) flag("attention", `${prev.host.id}: has results for ${previousMonth ?? "last month"} and none for ${month}`);
    for (const s of summaries) for (const id of Object.keys(s.products)) {
        const c = config.get(id);
        const why = c ? refusal(c, "run") : null;
        if (why) flag("attention", `${s.host.id}: results exist for a product that may not be run: ${why}`);
    }
    flags.sort((a, b) => (a.level === b.level ? 0 : a.level === "attention" ? -1 : 1));
    return { month, previousMonth, platforms, flags };
}

function checkRuns(s, flag) {
    for (const [id, p] of Object.entries(s.products)) {
        if (p.validRuns === 0) flag("attention", `${id} on ${s.host.id}: none of its ${p.runs} runs was valid, so it has no numbers`);
        else if (p.validRuns < p.runs) flag("info", `${id} on ${s.host.id}: ${p.runs - p.validRuns} of ${p.runs} runs were invalid and are left out`);
        for (const [kind, markers] of Object.entries(p.markers ?? {})) {
            const n = Math.max(0, ...Object.values(markers).map((m) => m.n));
            if (n > 0 && n < MIN_VALID_RUNS) flag("info", `${id} on ${s.host.id}: only ${n} valid ${kind} launches (fewer than ${MIN_VALID_RUNS}): the range says little`);
        }
    }
}

/** The sentences the claim rule allows between AgentMux and each other product of the same kind and platform. */
function claimsFor(s, config, flag) {
    const me = s.products.agentmux;
    if (!me) return [];
    const out = [];
    for (const [id, other] of Object.entries(s.products)) {
        if (id === "agentmux" || other.kind !== me.kind) continue;
        if (config.get(id) && refusal(config.get(id), "run")) continue;
        const loadOnly = config.get(id)?.include === "load-and-idle-only";
        for (const h of HEADLINES) {
            const a = h.pick(me);
            const b = h.pick(other);
            if (!a?.n || !b?.n) continue;
            if (loadOnly && !["cold-t1", "cold-t2", "warm-t2", "mem-S0"].includes(h.id)) continue;
            const c = compare(a, b);
            const fmt = formatOf(h.unit);
            const nameOf = config.get(id)?.name ?? id;
            const dagger = h.id.startsWith("mem-") && h.id !== "mem-S0" || h.id === "growth" ? " †" : "";
            if (c.verdict === "no-difference-beyond-spread") out.push({ metric: h.label, other: nameOf, verdict: c.verdict, text: `${h.label}: no difference beyond the spread between AgentMux and ${nameOf} (${fmt(a.median)} against ${fmt(b.median)})${dagger}` });
            else {
                const less = h.unit === "ms" ? (c.verdict === "lower" ? "faster than" : "slower than") : c.verdict === "lower" ? "lower than" : "higher than";
                out.push({ metric: h.label, other: nameOf, verdict: c.verdict, pct: c.pct, text: `${h.label}: AgentMux is ${less} ${nameOf}: ${fmt(a.median)} against ${fmt(b.median)} (${times(c.pct)})${dagger}` });
                if (c.verdict === "higher") flag("attention", `${s.host.id}: AgentMux is behind ${nameOf} on ${h.label.toLowerCase()} (${fmt(a.median)} against ${fmt(b.median)}, ${times(c.pct)})`);
            }
        }
    }
    return out;
}

/** Each product's headline numbers now against last month, with the claim rule deciding what counts as a change. */
function trendFor(s, prev, config, flag) {
    if (!prev) return [];
    const rows = [];
    for (const [id, p] of Object.entries(s.products).sort(([a], [b]) => byName(a, b))) {
        const before = prev.products[id];
        if (!before) {
            flag("info", `${id} on ${s.host.id}: new this month`);
            continue;
        }
        if (before.version !== p.version) flag("info", `${id} on ${s.host.id}: version ${before.version} last month, ${p.version} now`);
        const sameMetric = before.memoryMetric === p.memoryMetric;
        if (!sameMetric && p.memoryMetric) flag("info", `${id} on ${s.host.id}: memory is not compared with last month, which measured ${before.memoryMetric ?? "another number"} where this month measures ${p.memoryMetric}`);
        for (const h of HEADLINES) {
            if (h.unit !== "ms" && !sameMetric) continue;
            const now = h.pick(p);
            const was = h.pick(before);
            if (!now?.n || !was?.n) continue;
            const c = compare(now, was);
            const fmt = formatOf(h.unit);
            const change = c.verdict === "no-difference-beyond-spread" ? "no change beyond the spread" : c.verdict === "higher" ? "up" : "down";
            rows.push({ product: config.get(id)?.name ?? id, id, metric: h.label, was: fmt(was.median), now: fmt(now.median), change, pct: c.pct });
            if (c.verdict === "higher") flag(id === "agentmux" ? "attention" : "info", `${id} on ${s.host.id}: ${h.label.toLowerCase()} rose from ${fmt(was.median)} to ${fmt(now.median)} (${times(c.pct)})${id === "agentmux" ? ": a regression" : ""}`);
        }
    }
    return rows;
}

const table = (head, rows) => [`| ${head.join(" | ")} |`, `|${head.map(() => "---").join("|")}|`, ...rows.map((r) => `| ${r.join(" | ")} |`)].join("\n");

function loadTable(rows, kind) {
    const markers = ["t1Ms", "t2Ms", "t3Ms", "t4Ms"];
    const body = [];
    for (const r of rows) {
        const m = r.markers?.[kind];
        if (!m) continue;
        body.push([r.name + (r.include === "load-and-idle-only" ? " ‡" : ""), r.version, `${r.validRuns}/${r.runs}`, ...markers.map((k) => spread(m[k], seconds))]);
    }
    const complete = rows.filter((r) => r.markers?.[kind] && r.t3Rule === "start-screen-complete").length;
    const name = (k) => (k !== "t3Ms" || !complete ? MARKER_NAMES[k] : complete === body.length ? "T3 start screen complete" : "T3 start screen complete, or first echoed input");
    return body.length ? table(["Product", "Version", "Valid runs", ...markers.map(name)], body) : null;
}

function memoryTable(rows) {
    const states = STATE_ORDER.filter((st) => rows.some((r) => r.memory?.[st]));
    if (!states.length) return null;
    const body = rows.filter((r) => Object.keys(r.memory ?? {}).length).map((r) => [r.name + (r.include === "load-and-idle-only" ? " ‡" : ""), ...states.map((st) => (r.memory[st] ? `${spread(r.memory[st].median, size)}, peak ${size(r.memory[st].peak?.median)}${st === "S0" ? "" : " †"}` : "—"))]);
    return table(["Product", ...states.map((st) => `Memory ${st} (median, peak)`)], body);
}

function growthTable(rows) {
    const body = rows.filter((r) => r.growth).map((r) => [r.name, spread(r.growth.slopeBytesPerMin, (v) => `${size(v)}/min`), spread(r.growth.endBytes, size)]);
    return body.length ? table(["Product", "Growth per minute †", "At the end †"], body) : null;
}

/** The report as Markdown. */
export function renderMarkdown(report) {
    const out = [`# Competitive benchmark: ${report.month}`, ""];
    out.push("Memory is the platform's headline number summed over the product's whole process tree (private bytes on Windows, physical footprint on macOS, proportional set size on Linux). Each cell is the median over the valid runs with the lowest and highest in brackets. A difference is written only when the ranges do not overlap and the medians differ by at least 10% of the smaller one.", "");
    if (report.platforms.some((p) => p.kinds.some((k) => k.rows.some((r) => r.t3Rule === "start-screen-complete")))) out.push(`T3 start screen complete: ${START_SCREEN_RULE}`, "");
    out.push("‡ measured on load and idle memory only (the product cannot be pointed at a mock model). † measured while the product talked to the mock model, not a real one.", "");
    if (report.flags.length) {
        out.push("## Flags", "");
        for (const f of report.flags) out.push(`- ${f.level === "attention" ? "**Needs a look:**" : "Note:"} ${f.text}`);
        out.push("");
    } else out.push("## Flags", "", "None.", "");
    for (const p of report.platforms) {
        out.push(`## ${OS_NAMES[p.host.os]}: ${p.host.id}, ${p.host.osBuild}`, "");
        for (const k of p.kinds) {
            out.push(`### ${KIND_NAMES[k.kind]}`, "");
            for (const [kind, title] of [["cold", "Load, cold start"], ["warm", "Load, warm start"], ["first", "Load, first run"]]) {
                const t = loadTable(k.rows, kind);
                if (t) out.push(`**${title}**`, "", t, "");
            }
            const m = memoryTable(k.rows);
            if (m) out.push("**Memory**", "", m, "");
            const g = growthTable(k.rows);
            if (g) out.push("**Growth over the long run**", "", g, "");
        }
        if (p.claims.length) out.push("### What may be said", "", ...p.claims.map((c) => `- ${c.text}`), "");
        if (p.trend.length) {
            const prevName = report.previousMonth ?? "last month";
            out.push(`### Trend against ${prevName}`, "", table(["Product", "Number", prevName, "Now", "Change"], p.trend.map((t) => [t.product, t.metric, t.was, t.now, t.pct == null ? t.change : `${t.change}${t.change === "no change beyond the spread" ? "" : ` (${times(t.pct)})`}`])), "");
        }
    }
    out.push(`<!-- claim rule: ranges must not overlap and medians must differ by at least ${CLAIM_MIN_PCT}% of the smaller -->`, "");
    return out.join("\n");
}
