// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What every platform driver shares: running a program, the long-lived helper that watches the product's window (one JSON event
// per line of its output), and ending a tree of processes deepest first. A driver gives this module its own helper and its own
// way of listing and ending processes; the logic of waiting for events, keeping the tree's process list current for the helper and
// ordering an end is the same on every system and is tested once.

import { execFile, spawn as nodeSpawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

/** How often the driver writes the tree's process list for the helper to read, in milliseconds. */
export const PIDS_EVERY_MS = 100;

/** Runs a program and resolves with its output; rejects with its error text. The real system's answer, replaced in tests. */
export function execProgram(file, args, { timeoutMs = 60000, env } = {}) {
    return new Promise((resolve, reject) => {
        execFile(file, args, { maxBuffer: 64 * 1024 * 1024, timeout: timeoutMs, windowsHide: true, ...(env ? { env } : {}) }, (err, stdout, stderr) => {
            if (err) reject(new Error(`${file}: ${stderr || err.message}`));
            else resolve(String(stdout));
        });
    });
}

/** Starts a helper program whose standard output is one JSON event per line. Returns `{ onLine, stop }`; when the helper ends an `exit` event carries what it said on standard error. */
export function startLineHelper(file, args, { windowsHide = true, stdin = false, env } = {}) {
    const child = nodeSpawn(file, args, { stdio: [stdin ? "pipe" : "ignore", "pipe", "pipe"], windowsHide, ...(env ? { env } : {}) });
    if (stdin) child.stdin.on("error", () => {}); // the helper ended while a line was being written
    let text = "";
    const listeners = [];
    child.stdout.on("data", (chunk) => {
        text += chunk;
        let i;
        while ((i = text.indexOf("\n")) >= 0) {
            const line = text.slice(0, i).trim();
            text = text.slice(i + 1);
            if (line) for (const fn of listeners) fn(line);
        }
    });
    let errors = "";
    child.stderr.on("data", (chunk) => (errors += chunk));
    let ended = false;
    const end = (error) => {
        if (ended) return;
        ended = true;
        listeners.forEach((fn) => fn(JSON.stringify({ event: "exit", t: null, error })));
    };
    child.on("error", (e) => end(String(e.message ?? e)));
    // `close`, not `exit`: Node can report a process's exit before its standard output has delivered the last lines (a helper prints
    // its final event and ends at once), and an `exit` event ahead of that line would read as "the helper ended without it".
    // `close` comes after the output has ended, so every line is read first; a last line with no newline is read too.
    child.on("close", () => {
        const rest = text.trim();
        text = "";
        if (rest) for (const fn of listeners) fn(rest);
        end(errors.trim().slice(0, 500));
    });
    return { onLine: (fn) => listeners.push(fn), stop: () => child.kill(), write: (line) => child.stdin?.write(`${line}\n`) };
}

/**
 * The screen watcher of a driver: arm it before the product is launched, then ask for the first window, the first content and the
 * first echo. `startHelper({ pidsFile, echo, evidenceDir })` starts the system's helper; `writePids(file, list)` keeps the tree's
 * process list where the helper reads it. `beforeReady` (optional) runs before the helper starts, e.g. to build it.
 */
export function createWatcher({ now, sleep, startHelper, writePids = (file, list) => writeFileSync(file, list.join("\n")), beforeReady = null, readyTimeoutMs = 60000 }) {
    let armed = null;

    /** Waits for the helper's event `name` for up to `timeoutMs`; resolves with its time, or null (not reached, or the helper ended). */
    const eventTime = async (name, timeoutMs, refresh = null) => {
        const end = now() + timeoutMs;
        let nextPids = 0;
        for (;;) {
            if (armed.events[name]) return armed.events[name].t;
            if (armed.events.exit && !armed.events[name]) return null;
            if (now() >= end) return null;
            if (refresh && now() >= nextPids) {
                writePids(armed.pidsFile, [...new Set([...armed.seeded, ...(await refresh())])]);
                nextPids = now() + PIDS_EVERY_MS;
            }
            await sleep(5);
        }
    };

    const watcher = {
        /** Starts the helper and waits until it is ready, so its own start-up is never inside a marker. `echo: false` never types; `evidenceDir` is where it saves a picture at each step. */
        async arm({ echo = true, evidenceDir = null } = {}) {
            if (armed) return;
            if (beforeReady) await beforeReady();
            const dir = mkdtempSync(join(tmpdir(), "competitive-"));
            const pidsFile = join(dir, "pids.txt");
            writePids(pidsFile, []);
            const events = {};
            const helper = startHelper({ pidsFile, echo, evidenceDir });
            helper.onLine((line) => {
                try {
                    const e = JSON.parse(line);
                    events[e.event] = e;
                } catch {
                    // a line that is not an event is the helper's noise
                }
            });
            armed = { dir, pidsFile, events, helper, seeded: new Set() };
            const ready = await eventTime("ready", readyTimeoutMs);
            if (ready == null) {
                const why = events.exit?.error ?? `no answer in ${readyTimeoutMs / 1000} s`;
                await watcher.disarm();
                throw new Error(`the screen helper did not start: ${why}`);
            }
            if (events.ready.error) {
                const why = events.ready.error;
                await watcher.disarm();
                throw new Error(`the screen helper cannot watch this host: ${why}`);
            }
        },
        /**
         * Gives the helper the pids already known (the process just launched), without waiting for the tree's first full process
         * list: that list is a whole-system query, and the window time is stamped when the helper first sees a pid of the tree, so
         * until a pid reached it a window that was already up would be stamped late. Does nothing when the helper is not armed. The seeded pids stay in every later
         * list, so a list that has not yet caught up with the new process cannot take them away again.
         * It cannot name a window's owner that is not the launched process (a launcher that starts the real app, or an app whose window
         * a child process owns): those are seen after the first full list, which `firstWindow` keeps writing every PIDS_EVERY_MS.
         */
        seed(pids) {
            if (!armed) return;
            for (const pid of pids) armed.seeded.add(pid);
            writePids(armed.pidsFile, [...armed.seeded]);
        },
        async disarm() {
            if (!armed) return;
            const { helper, dir } = armed;
            armed = null;
            helper.stop();
            rmSync(dir, { recursive: true, force: true });
        },
        /** The first visible top-level window of the tree with a client area; the helper reads the tree's process list as the driver keeps it. */
        async firstWindow({ pids, timeoutMs }) {
            if (!armed) await watcher.arm();
            return eventTime("window", timeoutMs, pids);
        },
        /** The first frame whose picture differs from the window's first frame by more than a small share of its cells. */
        async firstContent({ timeoutMs }) {
            return armed ? eventTime("content", timeoutMs) : null;
        },
        /** The third marker as the helper reports it (see the driver contract's firstEcho). */
        async firstEcho({ timeoutMs }) {
            return armed ? eventTime("echo", timeoutMs) : null;
        },
        /** What the helper said about the third marker, for the run's notes: why there is none, or how much of the window it left out as moving by itself; null when there is nothing to say. */
        echoNote() {
            const e = armed?.events.echo;
            if (!e) return null;
            if (e.error) return `no third marker: ${e.error}`;
            return e.maskedCells > 0 ? `${e.maskedCells} cells of the window were left out of the third marker as moving by themselves` : null;
        },
    };
    return watcher;
}

/** Whether a process name is one of the `list` (another AgentMux, its server, an agent CLI): the name itself or one of its helpers ("AgentMux Helper"). */
export function isNotQuiet(name, list) {
    const n = String(name).toLowerCase().replace(/\.exe$/, "");
    return list.some((entry) => n === entry || n.startsWith(`${entry} `));
}

/** The processor's mean busy share from a series of samples, as the one sentence the drivers give when it is too high; null when it is low enough. */
export function busyReason(samples, maxLoadPct) {
    const mean = samples.reduce((sum, v) => sum + v, 0) / Math.max(1, samples.length);
    if (samples.length === 0 || mean > maxLoadPct) return `the processor averaged ${mean.toFixed(1)}% busy over ${samples.length} s (peak ${Math.max(0, ...samples)}%), above ${maxLoadPct}%`;
    return null;
}

/** The pids ordered so that a process comes before its parent among them: the deepest in the tree first. */
export function deepestFirst(snapshot, pids) {
    const byPid = new Map(snapshot.map((p) => [p.pid, p]));
    const depth = (pid, n = 0) => (n > 50 || !byPid.has(pid) || !pids.includes(byPid.get(pid).ppid) ? n : depth(byPid.get(pid).ppid, n + 1));
    return [...pids].sort((a, b) => depth(b) - depth(a));
}

/** Ends `pids` with `kill(ordered)` (the system's own way), then waits until none is left in `snapshot()`; throws when one stays. */
export async function endAll({ pids, snapshot, kill, sleep, tries = 50, everyMs = 200 }) {
    const ordered = deepestFirst(await snapshot(), pids);
    if (ordered.length > 0) await kill(ordered);
    for (let i = 0; i < tries; i++) {
        if ((await snapshot()).filter((p) => pids.includes(p.pid)).length === 0) return;
        await sleep(everyMs);
    }
    throw new Error(`could not end: ${pids.join(", ")}`);
}

/** Waits up to `waitMs` for none of `pids` to be in `snapshot()`; true when they left. */
export async function waitGone({ pids, snapshot, now, sleep, waitMs, everyMs = 250 }) {
    const end = now() + waitMs;
    while (now() < end) {
        if (!(await snapshot()).some((p) => pids.includes(p.pid))) return true;
        await sleep(everyMs);
    }
    return false;
}
