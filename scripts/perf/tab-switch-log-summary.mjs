#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * What the window tab switches in a host log cost, and which scripts filled the slow frames around each.
 *
 *   node scripts/perf/tab-switch-log-summary.mjs [--json] [--per-switch] [--all-frames] <host-log-file>...
 *
 * Read only: it streams each file once and prints numbers and script names (the function and the bundle file, never a
 * line's content, a title or a path to the user's files). It reads the host's JSON records (the page's console text is in
 * `fields.message`, the time in `timestamp`); a plain-text line has no time and so cannot be placed against a switch.
 *
 * Lines read (formats in frontend/app/store/tab-actions.ts and frontend/perf/long-frames.ts):
 *   [perf] tab-switch-swap to=<id> kind=warm|cold swap=<n>ms longest-task=<n>ms [superseded=true] [uncommitted=true] [first-frame=<n>ms]
 *   [tab-switch] to=<id> rpc=<n>ms [main-blocked=<n>ms] frames=<n>ms gated=<bool> browser-panes=<n> agent-panes=<n> rows=<n> heap=<n>MB ...
 *   [perf] tab-switch-dirty to=<id> busy-before=<n>ms arrived-1s=<n>(<mix>) pending-updates=<n>
 *   [perf] long-frame <n>ms ...; <n>ms <invoker type> <invoker> <function> @ <file>:<pos> [(forced layout <n>ms)]; ...
 *
 * A switch is a `tab-switch-swap` line: its click is the line's time minus its swap time. The long frames whose line was
 * written between 100 ms before that click and 50 ms after the line are the switch's. A frame's line is written when it
 * ends, so a frame is attributed to the switch it ends in.
 */
import { createReadStream } from "node:fs";
import { createInterface } from "node:readline";
import { splitFrameNotes } from "./host-log-summary.mjs";

const SWAP = /\[perf\] tab-switch-swap to=(\S+) kind=(\w+) swap=(\d+)ms longest-task=(\S+)(.*)$/;
const SWITCH =
    /\[tab-switch\] to=(\S+) rpc=(\S+?)(?: main-blocked=(\d+)ms)? frames=(\d+)ms gated=(\w+) browser-panes=(\d+) agent-panes=(\d+) rows=(\d+) heap=(\S+)/;
const DIRTY = /\[perf\] tab-switch-dirty to=(\S+) busy-before=(\S+) arrived-1s=(\d+)(?:\(([^)]*)\))? pending-updates=(\d+)/;
const LONG_FRAME = /\[perf\] long-frame (\d+)ms(?: \(blocking (\d+)ms\))?:(.*)$/;
const SCRIPT = /^(\d+)ms (.*?)(?: \(forced layout (\d+)ms\))?$/;
/** How long before the click, and after the swap line, a frame still belongs to the switch. */
export const LEAD_MS = 100;
export const TAIL_MS = 50;

/** The text and time (epoch ms, or null) of a host log line: a JSON record, or a plain line (no time). */
export function decode(line) {
    if (line.charCodeAt(0) === 123) {
        try {
            const rec = JSON.parse(line);
            const text = rec?.fields?.message;
            if (typeof text === "string") {
                const at = typeof rec.timestamp === "string" ? Date.parse(rec.timestamp) : NaN;
                return { text, at: Number.isFinite(at) ? at : null };
            }
        } catch {
            // not JSON: plain text below
        }
    }
    return { text: line, at: null };
}

const orNull = (s) => (s && /^\d+/.test(s) ? Number.parseInt(s, 10) : null);

/** The scripts of a long-frame line as [{ key, ms, forced }]; the key has no time and no position. */
export function scriptsOf(rest) {
    const out = [];
    for (const seg of splitFrameNotes(rest).body.split("; ").slice(1)) {
        const m = SCRIPT.exec(seg.trim());
        if (!m) continue;
        const key = m[2].replace(/:\d+$/, "").trim();
        out.push({ key, ms: Number(m[1]), forced: Number(m[3] ?? 0) });
    }
    return out;
}

/** Reads the lines of the files into { swaps, switches, dirties, frames }, each with its time. */
export async function readLog(paths) {
    const swaps = [];
    const switches = [];
    const dirties = [];
    const frames = [];
    for (const path of paths) {
        const rl = createInterface({ input: createReadStream(path, { encoding: "utf8" }), crlfDelay: Infinity });
        for await (const raw of rl) {
            if (!raw.includes("tab-switch") && !raw.includes("long-frame")) continue;
            const { text, at } = decode(raw);
            let m = SWAP.exec(text);
            if (m) {
                swaps.push({ at, to: m[1], kind: m[2], swap: Number(m[3]), longest: orNull(m[4]), first: orNull(/first-frame=(\d+)ms/.exec(m[5])?.[1]), shells: orNull(/shells=(\d+)ms/.exec(m[5])?.[1]), flags: m[5].trim() });
                continue;
            }
            m = SWITCH.exec(text);
            if (m) {
                switches.push({
                    at, to: m[1], rpc: orNull(m[2]), blocked: m[3] == null ? null : Number(m[3]), frames: Number(m[4]),
                    gated: m[5] === "true", browserPanes: Number(m[6]), agentPanes: Number(m[7]), rows: Number(m[8]),
                });
                continue;
            }
            m = DIRTY.exec(text);
            if (m) {
                dirties.push({ at, to: m[1], busyBefore: orNull(m[2]), arrived: Number(m[3]), mix: m[4] ?? "", pending: Number(m[5]) });
                continue;
            }
            m = LONG_FRAME.exec(text);
            if (m) {
                const notes = splitFrameNotes(m[3]);
                frames.push({ at, ms: Number(m[1]), blocking: Number(m[2] ?? 0), state: notes.state, notLogged: notes.notLogged, scripts: scriptsOf(m[3]) });
            }
        }
    }
    return { swaps, switches, dirties, frames };
}

/** Pairs each swap with the frames that ended in its window; swaps with no time are kept without frames. */
export function attribute({ swaps, frames }) {
    const timed = frames.filter((f) => f.at != null).sort((a, b) => a.at - b.at);
    return swaps.map((s) => {
        if (s.at == null) return { ...s, frames: [] };
        const from = s.at - s.swap - LEAD_MS;
        const to = s.at + TAIL_MS;
        return { ...s, frames: timed.filter((f) => f.at >= from && f.at <= to) };
    });
}

/** The scripts of the frames in all the switches, by total time: { key, n, ms, forced, switches }. */
export function rank(switchesWithFrames) {
    const by = new Map();
    for (const [i, s] of switchesWithFrames.entries()) {
        for (const f of s.frames) {
            for (const sc of f.scripts) {
                const e = by.get(sc.key) ?? { key: sc.key, n: 0, ms: 0, forced: 0, seen: new Set() };
                e.n++;
                e.ms += sc.ms;
                e.forced += sc.forced;
                e.seen.add(i);
                by.set(sc.key, e);
            }
        }
    }
    return [...by.values()]
        .map(({ seen, ...e }) => ({ ...e, switches: seen.size }))
        .sort((a, b) => b.ms - a.ms);
}

const sum = (list, f) => list.reduce((n, x) => n + f(x), 0);

export function format({ attributed, switches, dirties }, { perSwitch = false, top = 12, whole = null } = {}) {
    const out = [];
    const timed = attributed.filter((s) => s.at != null);
    const real = attributed.filter((s) => !s.flags.includes("superseded") && !s.flags.includes("uncommitted"));
    const swaps = real.map((s) => s.swap).sort((a, b) => a - b);
    const p = (q) => (swaps.length ? swaps[Math.min(swaps.length - 1, Math.ceil(q * swaps.length) - 1)] : 0);
    out.push(
        `switches: ${attributed.length} (${real.length} counted; ${attributed.length - timed.length} without a time) ` +
            `swap ms median ${p(0.5)} p95 ${p(0.95)} max ${swaps.at(-1) ?? 0}; ` +
            `cold ${real.filter((s) => s.kind === "cold").length} warm ${real.filter((s) => s.kind === "warm").length}`
    );
    const firsts = real.filter((s) => s.first != null);
    if (firsts.length) {
        const med = (list) => [...list].sort((a, b) => a - b)[Math.floor(list.length / 2)];
        out.push(
            `click to first frame (ms) median ${med(firsts.map((s) => s.first))}, frame after it adds median ${med(firsts.map((s) => s.swap - s.first))} ` +
                `(${firsts.length} switches with the field)`
        );
    }
    const shown = real.filter((s) => s.shells != null);
    if (shown.length) {
        out.push(`click to pane shells handed to the frame (ms), ${shown.length} cold switches: median ${[...shown.map((s) => s.shells)].sort((a, b) => a - b)[Math.floor(shown.length / 2)]}, max ${Math.max(...shown.map((s) => s.shells))}`);
    }
    const ft = sum(timed, (s) => sum(s.frames, (f) => f.ms));
    out.push(`slow frames in switch windows: ${sum(timed, (s) => s.frames.length)}, ${ft} ms in all`);
    const ranked = rank(timed);
    const total = sum(ranked, (r) => r.ms) || 1;
    const forced = sum(ranked, (r) => r.forced);
    out.push(`script time named in them: ${total} ms, of which forced layout ${forced} ms (${Math.round((100 * forced) / total)}%)`);
    out.push("top scripts by total ms (n frames, forced layout ms, in how many switches):");
    for (const r of ranked.slice(0, top)) {
        out.push(`  ${String(r.ms).padStart(6)} ms ${String(r.n).padStart(4)}x forced ${String(r.forced).padStart(6)} ms ${String(r.switches).padStart(3)} sw  ${r.key}`);
    }
    const dirtyBusy = dirties.map((d) => d.busyBefore).filter((v) => v != null);
    if (dirtyBusy.length) out.push(`busy 1 s before the click (ms): median ${[...dirtyBusy].sort((a, b) => a - b)[Math.floor(dirtyBusy.length / 2)]}, max ${Math.max(...dirtyBusy)}; updates arrived in that second: max ${Math.max(...dirties.map((d) => d.arrived))}`);
    const frameMs = switches.map((s) => s.frames);
    if (frameMs.length) out.push(`[tab-switch] frames= ms: median ${[...frameMs].sort((a, b) => a - b)[Math.floor(frameMs.length / 2)]}, max ${Math.max(...frameMs)} (to two frames after the backend's answer)`);
    if (whole) {
        const all = rankAll(whole.frames);
        const t = sum(all, (r) => r.ms) || 1;
        out.push(`all ${whole.frames.length} long frames in the log: script time named ${t} ms, forced layout ${sum(all, (r) => r.forced)} ms; top scripts by total ms:`);
        for (const r of all.slice(0, top)) {
            out.push(`  ${String(r.ms).padStart(7)} ms ${String(r.n).padStart(5)}x forced ${String(r.forced).padStart(7)} ms  ${r.key}`);
        }
    }
    if (perSwitch) {
        for (const s of attributed) {
            const t = s.at == null ? "no time" : new Date(s.at).toISOString().slice(11, 23);
            out.push(`  ${t} ${s.kind} swap=${s.swap}ms longest-task=${s.longest ?? "n/a"} first-frame=${s.first ?? "n/a"} shells=${s.shells ?? "n/a"} ${s.flags.replace(/\s*(first-frame|shells)=\d+ms/g, "")} frames=${s.frames.length} (${sum(s.frames, (f) => f.ms)} ms)`);
        }
    }
    return out.join("\n");
}

/** The scripts of every long frame in the log (not only the switches'), by total ms: what keeps the page busy. */
export function rankAll(frames) {
    return rank([{ frames }]);
}

export function toJson({ attributed, switches, dirties }) {
    const timed = attributed.filter((s) => s.at != null);
    return { switches: attributed.map(({ frames, ...s }) => ({ ...s, frames: frames.length, frameMs: sum(frames, (f) => f.ms) })), rank: rank(timed), tabSwitchLines: switches.length, dirtyLines: dirties.length };
}

import { pathToFileURL } from "node:url";
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
    const args = process.argv.slice(2);
    const files = args.filter((a) => !a.startsWith("--"));
    if (files.length === 0) {
        console.error("usage: node scripts/perf/tab-switch-log-summary.mjs [--json] [--per-switch] [--all-frames] <host-log-file>...");
        process.exit(2);
    }
    readLog(files).then((log) => {
        const attributed = attribute(log);
        const all = { attributed, switches: log.switches, dirties: log.dirties };
        console.log(args.includes("--json") ? JSON.stringify(toJson(all), null, 2) : format(all, { perSwitch: args.includes("--per-switch"), whole: args.includes("--all-frames") ? { frames: log.frames } : null }));
    });
}
