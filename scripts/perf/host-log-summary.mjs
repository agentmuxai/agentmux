#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * Counts the page's `[perf]` lines in host log files, per version and per day, so a regression in typing or scrolling
 * can be dated and compared across releases without a lab run.
 *
 *   node scripts/perf/host-log-summary.mjs [--json] [--no-days] <host-log-file>...
 *
 * With --dist <dir> (or --dist <version>=<dir>, repeatable) the build's bundles and source maps name each script by its
 * source file, line and function instead of the minified index-<hash>.js:<offset> (resolve-names.mjs); use the build
 * the log was written by.
 *
 * Read only: it streams each file once and prints numbers. It never prints a line's content, only block ids (the first
 * 8 characters, as the page logs them). The version comes from `v0.60.45` or `0.60.45` in the file's path; the day
 * from a leading `YYYY-MM-DD` on the line, else the file's date suffix (`.2026-11-28`).
 *
 * Each metric is reported as `lines/p95/max` (a 95th percentile of the lines that carry it, and the largest).
 *
 * Lines read (formats in frontend/app/view/agent/stream-scheduler.ts and frontend/perf/*.ts):
 *   [perf] slow-flush block=<id8> <n>ms [more=1 msgs=N kept=N nodes=N updates=N chunks=N shell=N] [(+<k> slow flushes not logged)]
 *   [perf] long-frame <n>ms [(blocking <n>ms)]: scripts <n>ms, ...; <n>ms <invoker> <function> @ <file>:<pos> ...
 *   [perf] slow-interaction <event> <n>ms (input delay <n>ms, processing <n>ms, presentation <n>ms) ... view=<type>
 *   [perf] frame-sample ... frames=<n> over17=<n> over33=<n> over50=<n> worst=<n>ms
 */
import { createReadStream } from "node:fs";
import { createInterface } from "node:readline";
import { basename } from "node:path";
import { pathToFileURL } from "node:url";
import { createResolver } from "./resolve-names.mjs";

const SLOW_FLUSH = /\[perf\] slow-flush block=(\S+) (\d+)ms(.*)$/;
const SLOW_FLUSH_SKIPPED = /\(\+(\d+) slow flushes not logged\)/;
const SLOW_FLUSH_FIELD = /\b([a-z]+)=(\d+)\b/g;
const LONG_FRAME = /\[perf\] long-frame (\d+)ms(?: \(blocking (\d+)ms\))?:(.*)$/;
const LONG_FRAME_SKIPPED = /\(\+(\d+) long frames not logged\)/;
const SLOW_INTERACTION =
    /\[perf\] slow-interaction (\S+) (\d+)ms \(input delay (\d+)ms, processing (\d+)ms, presentation (\d+)ms\)(.*)$/;
const FRAME_SAMPLE =
    /\[perf\] frame-sample .*?(?:gesture=(\w+) )?period=(\d+)s frames=(\d+) over17=(\d+) over33=(\d+) over50=(\d+) worst=(\d+)ms/;
const VERSION_IN_PATH = /v?(\d+\.\d+\.\d+)/;
const DAY_IN_NAME = /(\d{4}-\d{2}-\d{2})/;
const DAY_IN_LINE = /^\[?(\d{4}-\d{2}-\d{2})/;
/**
 * A long-frame line's trailing notes, taken off its body: ` [page hidden]` or ` [window not focused]` (when the page
 * was not in view) and then ` (+N long frames not logged)` (frames the rate limit dropped). Left on the last script's
 * segment they would hide its `(forced layout n ms)` and split one script into two keys.
 */
export function splitFrameNotes(rest) {
    let body = rest;
    let notLogged = 0;
    let state = "";
    for (;;) {
        const skipped = /\s*\(\+(\d+) long frames not logged\)\s*$/.exec(body);
        if (skipped) {
            notLogged += Number(skipped[1]);
            body = body.slice(0, skipped.index);
            continue;
        }
        const note = /\s*\[(page hidden|window not focused)\]\s*$/.exec(body);
        if (!note) return { body, notLogged, state };
        state = note[1];
        body = body.slice(0, note.index);
    }
}

/**
 * The slowest script of a long-frame line, as `<invoker type> <invoker> <function> @ <file>`, without its time or
 * position. A released build is minified, so the stream scheduler's frame callback reads as `user-callback
 * FrameRequestCallback <short name> @ <bundle>`: the name is only comparable inside one version.
 */
export function slowestScript(rest) {
    const segments = splitFrameNotes(rest).body.split("; ");
    const seg = segments[1];
    if (!seg || !/^\d+ms /.test(seg)) return null;
    return seg
        .replace(/^\d+ms /, "")
        .replace(/ \(forced layout \d+ms\)/, "")
        .replace(/(\.js):\d+$/, "$1")
        .trim();
}

/** Which group an Event Timing name belongs to; the four groups the regression is judged on, then the rest. */
export function eventGroup(name) {
    if (name === "keydown") return "keydown";
    if (name === "keyup" || name === "keypress") return "keyup";
    if (name === "wheel" || name === "scroll" || name === "touchmove") return "wheel";
    if (name.startsWith("pointer") || name.startsWith("mouse") || name === "click") return "pointer";
    return "other";
}

export const newBucket = () => ({ values: new Map(), counts: new Map() });

function push(bucket, metric, value) {
    const list = bucket.values.get(metric);
    if (list) list.push(value);
    else bucket.values.set(metric, [value]);
}

function count(bucket, key, n = 1) {
    bucket.counts.set(key, (bucket.counts.get(key) ?? 0) + n);
}

/** Add one log line to a bucket. Lines that are not recognised are ignored. */
export function addLine(bucket, line, blocks, scripts) {
    if (!line.includes("[perf]")) return;
    let m = SLOW_FLUSH.exec(line);
    if (m) {
        const ms = Number(m[2]);
        push(bucket, "flush.ms", ms);
        count(bucket, "flush.notLogged", Number(SLOW_FLUSH_SKIPPED.exec(m[3])?.[1] ?? 0));
        for (const f of m[3].matchAll(SLOW_FLUSH_FIELD)) push(bucket, `flush.${f[1]}`, Number(f[2]));
        if (blocks) {
            const b = blocks.get(m[1]) ?? { n: 0, worst: 0, totalMs: 0 };
            b.n++;
            b.worst = Math.max(b.worst, ms);
            b.totalMs += ms;
            blocks.set(m[1], b);
        }
        return;
    }
    m = LONG_FRAME.exec(line);
    if (m) {
        const ms = Number(m[1]);
        push(bucket, "frame.ms", ms);
        const top = slowestScript(m[3]);
        if (top && top.includes("FrameRequestCallback")) push(bucket, "frame.raf.ms", ms);
        if (top && scripts) {
            const t = scripts.get(top) ?? { n: 0, worst: 0, totalMs: 0 };
            t.n++;
            t.worst = Math.max(t.worst, ms);
            t.totalMs += ms;
            scripts.set(top, t);
        }
        count(bucket, "frame.notLogged", Number(LONG_FRAME_SKIPPED.exec(line)?.[1] ?? 0));
        return;
    }
    m = SLOW_INTERACTION.exec(line);
    if (m) {
        const g = eventGroup(m[1]);
        push(bucket, `${g}.ms`, Number(m[2]));
        push(bucket, `${g}.delay`, Number(m[3]));
        push(bucket, `${g}.processing`, Number(m[4]));
        push(bucket, `${g}.presentation`, Number(m[5]));
        return;
    }
    m = FRAME_SAMPLE.exec(line);
    if (m) {
        // Builds before the gesture field have no `gesture=`: those lines are counted under "all" only.
        for (const g of m[1] ? ["all", m[1]] : ["all"]) {
            const k = g === "all" ? "sample" : `sample.${g}`;
            count(bucket, `${k}.lines`);
            count(bucket, `${k}.frames`, Number(m[3]));
            count(bucket, `${k}.over17`, Number(m[4]));
            count(bucket, `${k}.over33`, Number(m[5]));
            count(bucket, `${k}.over50`, Number(m[6]));
            push(bucket, `${k}.worst`, Number(m[7]));
        }
    }
}

export function versionOf(path) {
    return VERSION_IN_PATH.exec(path.replace(/\\/g, "/").split("/").slice(-3).join("/"))?.[1] ?? "unknown";
}

export function dayOf(path, line, recordDay) {
    return recordDay ?? DAY_IN_LINE.exec(line)?.[1] ?? DAY_IN_NAME.exec(basename(path))?.[1] ?? "unknown";
}

/** The largest of a list; a loop, because spreading a long list into `Math.max` overflows the call stack. */
export function maxOf(list) {
    let max = Number.NEGATIVE_INFINITY;
    for (const v of list) if (v > max) max = v;
    return max;
}

/**
 * A host log line as `{ text, day }`. The host writes JSON records (`{"timestamp":..., "fields":{"message":...}}`) with
 * the page's console text in `fields.message`; a line that is not such a record is plain text and is used as it is.
 */
export function decodeLine(line) {
    if (line.charCodeAt(0) === 123 /* { */) {
        try {
            const rec = JSON.parse(line);
            const message = rec?.fields?.message;
            if (typeof message === "string") {
                const day = typeof rec.timestamp === "string" ? DAY_IN_LINE.exec(rec.timestamp)?.[1] : undefined;
                return { text: message, day };
            }
        } catch {
            // not JSON after all: read it as text
        }
    }
    return { text: line, day: undefined };
}

/** The p-th percentile (0..1) of a list, nearest rank; 0 for an empty list. */
export function percentile(list, p) {
    if (!list || list.length === 0) return 0;
    const sorted = [...list].sort((a, b) => a - b);
    return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil(p * sorted.length) - 1))];
}

/** `lines/p95/max` of a metric, or `-` when it has no lines. */
export function stat(bucket, metric) {
    const list = bucket.values.get(metric);
    if (!list || list.length === 0) return "-";
    return `${list.length}/${Math.round(percentile(list, 0.95))}/${maxOf(list)}`;
}

/** Read the files and return Map<version, {total, days: Map<day, bucket>, blocks: Map<id8, {n, worst, totalMs}>}>. */
export async function summarize(paths, { dists = new Map() } = {}) {
    const resolvers = new Map();
    const resolverFor = (version) => {
        const dir = dists.get(version) ?? dists.get("*");
        if (!dir) return null;
        if (!resolvers.has(dir)) resolvers.set(dir, createResolver(dir));
        return resolvers.get(dir);
    };
    const versions = new Map();
    for (const path of paths) {
        const version = versionOf(path);
        const entry = versions.get(version) ?? { total: newBucket(), days: new Map(), blocks: new Map(), scripts: new Map() };
        versions.set(version, entry);
        const resolver = resolverFor(version);
        const rl = createInterface({ input: createReadStream(path, { encoding: "utf8" }), crlfDelay: Infinity });
        for await (const raw of rl) {
            if (!raw.includes("[perf]")) continue;
            const decoded = decodeLine(raw);
            const text = resolver ? resolver.rewrite(decoded.text) : decoded.text;
            const recordDay = decoded.day;
            const day = dayOf(path, text, recordDay);
            const dayBucket = entry.days.get(day) ?? newBucket();
            entry.days.set(day, dayBucket);
            addLine(entry.total, text, entry.blocks, entry.scripts);
            addLine(dayBucket, text);
        }
    }
    return versions;
}

const topBlocks = (blocks, n = 3) =>
    [...blocks.entries()]
        .sort((a, b) => b[1].totalMs - a[1].totalMs)
        .slice(0, n)
        .map(([id, b]) => `${id}:${b.n}x/${b.worst}ms`)
        .join(" ");

const topScripts = (scripts, n = 3) =>
    [...scripts.entries()]
        .sort((a, b) => b[1].totalMs - a[1].totalMs)
        .slice(0, n)
        .map(([key, t]) => `${key} ${t.n}x/${t.worst}ms`)
        .join(" | ");

/** Columns are `lines/p95/max` in ms; interaction columns split into processing and presentation. */
const COLUMNS = [
    ["flush", "flush.ms"],
    ["frame", "frame.ms"],
    ["frame:raf", "frame.raf.ms"],
    ["keydown", "keydown.ms"],
    ["kd:proc", "keydown.processing"],
    ["kd:pres", "keydown.presentation"],
    ["kd:delay", "keydown.delay"],
    ["keyup", "keyup.ms"],
    ["wheel", "wheel.ms"],
    ["wh:proc", "wheel.processing"],
    ["wh:pres", "wheel.presentation"],
    ["pointer", "pointer.ms"],
    ["sample.worst", "sample.worst"],
    ["scroll.worst", "sample.scroll.worst"],
    ["key.worst", "sample.key.worst"],
];

function row(label, bucket) {
    const cells = COLUMNS.map(([name, metric]) => `${name}=${stat(bucket, metric)}`);
    const over = ["over33", "over50"].map((k) => `${k}=${bucket.counts.get(`sample.${k}`) ?? 0}`);
    const lost = (bucket.counts.get("flush.notLogged") ?? 0) + (bucket.counts.get("frame.notLogged") ?? 0);
    return `${label.padEnd(11)} ${cells.join(" ")} ${over.join(" ")} notLogged=${lost}`;
}

export function format(versions, { days = true } = {}) {
    const out = ["columns are lines/p95/max in ms; flush = [perf] slow-flush, frame = long-frame, frame:raf = frames whose slowest script is a requestAnimationFrame callback (the stream scheduler's is one)"];
    const keys = [...versions.keys()].sort((a, b) => a.localeCompare(b, undefined, { numeric: true }));
    for (const v of keys) {
        const e = versions.get(v);
        out.push(row(v, e.total));
        const top = topBlocks(e.blocks);
        if (top) out.push(`${"".padEnd(11)} slow-flush blocks by total ms: ${top}`);
        const slowest = topScripts(e.scripts);
        if (slowest) out.push(`${"".padEnd(11)} long-frame slowest script by total ms: ${slowest}`);
        if (days) for (const d of [...e.days.keys()].sort()) out.push(`  ${row(d, e.days.get(d))}`);
    }
    return out.join("\n");
}

export function toJson(versions) {
    const bucketJson = (b) => ({
        counts: Object.fromEntries(b.counts),
        metrics: Object.fromEntries(
            [...b.values.entries()].map(([k, list]) => [
                k,
                { lines: list.length, p95: Math.round(percentile(list, 0.95)), max: maxOf(list) },
            ])
        ),
    });
    return Object.fromEntries(
        [...versions.entries()].map(([v, e]) => [
            v,
            {
                ...bucketJson(e.total),
                blocks: Object.fromEntries(e.blocks),
                scripts: Object.fromEntries(e.scripts),
                days: Object.fromEntries([...e.days.entries()].map(([d, b]) => [d, bucketJson(b)])),
            },
        ])
    );
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    const args = process.argv.slice(2);
    const dists = new Map();
    const files = [];
    for (let i = 0; i < args.length; i++) {
        if (args[i] === "--dist") {
            const v = String(args[++i] ?? "");
            const eq = v.indexOf("=");
            if (eq > 0) dists.set(v.slice(0, eq), v.slice(eq + 1));
            else dists.set("*", v);
        } else if (!args[i].startsWith("--")) files.push(args[i]);
    }
    if (files.length === 0) {
        console.error("usage: node scripts/perf/host-log-summary.mjs [--json] [--no-days] [--dist [version=]<dir>] <host-log-file>...");
        process.exit(2);
    }
    summarize(files, { dists }).then((versions) => {
        console.log(
            args.includes("--json")
                ? JSON.stringify(toJson(versions), null, 2)
                : format(versions, { days: !args.includes("--no-days") })
        );
    });
}
