#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
/*
 * One reader for a run's typing telemetry: percentiles, stalls over 250 ms by cause, the long frames and their slowest
 * scripts, the stall records by side (the page, a busy host, a slow call to the host) with the host's load around them,
 * the top re-run suspects, and the before and after of two runs.
 *
 *   node scripts/perf/perf-report.mjs [--json] [--dist [version=]<dir>] <host-log-file>...
 *   node scripts/perf/perf-report.mjs [--json] [--dist ...] <before-log>... --vs <after-log>...
 *
 * Reads host logs (JSON records or plain text) as host-log-summary.mjs does, read only, and prints numbers and element
 * and script names, never a line's text. With --dist the build's source maps name the slow scripts (resolve-names.mjs).
 * With --vs the first group of files is the before and the second the after; a metric is marked better or worse when
 * it moved by a fifth or more. A typing window's percentiles cannot be merged exactly, so a run's are the windows'
 * averaged by their keys (`p99` below), with the worst window's beside it.
 */
import { createReadStream } from "node:fs";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";
import { addLine, decodeLine, maxOf, newBucket, percentile, stat, versionOf } from "./host-log-summary.mjs";
import {
    addCensus,
    addStall,
    addTyping,
    censusTop,
    newRun,
    parseCensus,
    parseStallRecord,
    parseTyping,
    typingTotals,
} from "./perf-report-parse.mjs";
import { createResolver } from "./resolve-names.mjs";

/** Read the files into one run: typing and census windows, and the long frames (host-log-summary's buckets). */
export async function readRun(paths, { dists = new Map() } = {}) {
    const run = newRun();
    run.bucket = newBucket();
    run.scripts = new Map();
    run.versions = new Set();
    const resolvers = new Map();
    for (const path of paths) {
        const version = versionOf(path);
        run.versions.add(version);
        const dir = dists.get(version) ?? dists.get("*");
        if (dir && !resolvers.has(dir)) resolvers.set(dir, createResolver(dir));
        const resolver = dir ? resolvers.get(dir) : null;
        const rl = createInterface({ input: createReadStream(path, { encoding: "utf8" }), crlfDelay: Infinity });
        for await (const raw of rl) {
            if (!raw.includes("[perf]")) continue;
            const decoded = decodeLine(raw).text;
            const text = resolver ? resolver.rewrite(decoded) : decoded;
            const typing = parseTyping(text);
            if (typing) addTyping(run, typing);
            const census = typing ? null : parseCensus(text);
            if (census) addCensus(run, census);
            const stall = typing || census ? null : parseStallRecord(text);
            if (stall) addStall(run, stall);
            if (!typing && !census && !stall) addLine(run.bucket, text, undefined, run.scripts);
        }
    }
    return run;
}

const topScripts = (scripts, n = 3) =>
    [...scripts.entries()]
        .sort((a, b) => b[1].totalMs - a[1].totalMs)
        .slice(0, n)
        .map(([key, t]) => ({ script: key, n: t.n, worst: t.worst, totalMs: t.totalMs }));

/** The run as plain data: what both the text and the JSON output print. */
export function summarizeRun(run) {
    const typing = {};
    for (const [surface, s] of run.typing) typing[surface] = typingTotals(s);
    const frames = run.bucket.values.get("frame.ms") ?? [];
    return {
        versions: [...run.versions],
        typing,
        frames: { n: frames.length, p95: Math.round(percentile(frames, 0.95)), max: frames.length ? maxOf(frames) : 0, stat: stat(run.bucket, "frame.ms") },
        slowestScripts: topScripts(run.scripts),
        census: { windows: run.censusWindows, top: censusTop(run) },
        stalls: run.stalls ?? { n: 0, bySide: {}, byReason: {}, hostPeak: 0, srvPeak: 0, cefPeak: 0, withHost: 0 },
    };
}

const causeText = (causes) =>
    Object.entries(causes)
        .sort((a, b) => b[1] - a[1])
        .map(([c, n]) => `${c}:${n}`)
        .join(" ") || "none";

/** The stall records as one line: how many, on which side, and the highest host load seen around one. */
function stallText(st) {
    if (st.n === 0) return "stall records: none";
    const side = Object.entries(st.bySide).sort((a, b) => b[1] - a[1]).map(([k, n]) => `${k}:${n}`).join(" ");
    const host = st.withHost > 0 ? `; host CPU peak ${st.hostPeak}% (srv ${st.srvPeak}%, desktop host ${st.cefPeak}%) in ${st.withHost} of them` : "; no host load in them";
    return `stall records: ${st.n} by side ${side}${host}`;
}

/** The run as text. */
export function formatRun(sum) {
    const out = [`versions: ${sum.versions.join(", ") || "-"}`];
    const surfaces = Object.keys(sum.typing);
    if (surfaces.length === 0) out.push("typing: no key-to-paint lines");
    for (const s of surfaces) {
        const t = sum.typing[s];
        out.push(
            `typing ${s}: ${t.windows} windows, ${t.keys} keys; median ${t.median} ms, p95 ${t.p95} ms, p99 ${t.p99} ms (worst window ${t.worstP99} ms), worst ${t.worst} ms; ` +
                `stalls over 100 ms ${t.stalls100}, over 250 ms ${t.stalls250} (${t.stalls250Per1000} per 1000 keys); causes ${causeText(t.causes)}`
        );
    }
    out.push(stallText(sum.stalls));
    out.push(`long frames (lines/p95/max ms): ${sum.frames.stat}`);
    for (const s of sum.slowestScripts) out.push(`  slowest script: ${s.script} ${s.n}x, worst ${s.worst} ms, total ${s.totalMs} ms`);
    if (sum.census.top.length === 0) out.push("census: no lines");
    else out.push(`census over ${sum.census.windows} windows, by count per key:`);
    for (const r of sum.census.top) out.push(`  ${r.suspect ? "SUSPECT " : ""}${r.group} ${r.name}: ${r.n} (${r.perKey.toFixed(2)}/key, in ${r.windows} windows)`);
    return out.join("\n");
}

/** `before -> after (+n%)` with a verdict when it moved a fifth or more; lower is better. */
export function delta(before, after) {
    if (!before && !after) return "0 -> 0";
    const pct = before ? Math.round((100 * (after - before)) / before) : 100;
    const verdict = Math.abs(pct) < 20 ? "" : pct < 0 ? " better" : " worse";
    return `${before} -> ${after} (${pct >= 0 ? "+" : ""}${pct}%)${verdict}`;
}

const hostSide = (st) => (st.bySide["ipc-wait"] ?? 0) + (st.bySide["host-busy"] ?? 0);

/** The before and after of two runs, as text. */
export function formatCompare(a, b) {
    const out = [];
    for (const s of new Set([...Object.keys(a.typing), ...Object.keys(b.typing)])) {
        const x = a.typing[s];
        const y = b.typing[s];
        if (!x || !y) {
            out.push(`typing ${s}: only in the ${x ? "before" : "after"} run`);
            continue;
        }
        out.push(`typing ${s} (keys ${x.keys} -> ${y.keys}):`);
        for (const [label, key] of [["median ms", "median"], ["p95 ms", "p95"], ["p99 ms", "p99"], ["worst window p99 ms", "worstP99"], ["stalls over 250 ms per 1000 keys", "stalls250Per1000"]]) {
            out.push(`  ${label}: ${delta(x[key], y[key])}`);
        }
    }
    out.push(`long frames over 50 ms: ${delta(a.frames.n, b.frames.n)}; max ms: ${delta(a.frames.max, b.frames.max)}`);
    out.push(`stall records: ${delta(a.stalls.n, b.stalls.n)}; on the host's side (ipc-wait or host-busy): ${delta(hostSide(a.stalls), hostSide(b.stalls))}`);
    const was = new Map(a.census.top.map((r) => [`${r.group} ${r.name}`, r]));
    const seen = new Set();
    for (const r of b.census.top) {
        const id = `${r.group} ${r.name}`;
        seen.add(id);
        const before = was.get(id);
        out.push(`  census ${r.suspect ? "SUSPECT " : ""}${id}: ${before ? before.perKey.toFixed(2) : "-"} -> ${r.perKey.toFixed(2)} per key`);
    }
    for (const [id, r] of was) if (!seen.has(id)) out.push(`  census ${id}: ${r.perKey.toFixed(2)} -> not in the top`);
    return out.join("\n");
}

function parseArgs(argv) {
    const o = { json: false, dists: new Map(), before: [], after: null };
    let into = o.before;
    for (let i = 0; i < argv.length; i++) {
        const a = argv[i];
        if (a === "--json") o.json = true;
        else if (a === "--vs") into = o.after = [];
        else if (a === "--dist") {
            const v = String(argv[++i] ?? "");
            const eq = v.indexOf("=");
            if (eq > 0) o.dists.set(v.slice(0, eq), v.slice(eq + 1));
            else o.dists.set("*", v);
        } else if (!a.startsWith("--")) into.push(a);
    }
    return o;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    const o = parseArgs(process.argv.slice(2));
    if (o.before.length === 0 || (o.after && o.after.length === 0)) {
        console.error("usage: node scripts/perf/perf-report.mjs [--json] [--dist [version=]<dir>] <host-log-file>... [--vs <host-log-file>...]");
        process.exit(2);
    }
    const a = summarizeRun(await readRun(o.before, { dists: o.dists }));
    const b = o.after ? summarizeRun(await readRun(o.after, { dists: o.dists })) : null;
    if (o.json) console.log(JSON.stringify(b ? { before: a, after: b } : a, null, 2));
    else console.log(b ? formatCompare(a, b) : formatRun(a));
}
