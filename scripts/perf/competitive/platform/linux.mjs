// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Linux platform driver. Processes, their start times and the headline memory number come straight from /proc: the number is
// the proportional set size (PSS, from `smaps_rollup`), which splits a shared page fairly between the processes that share it.
// The product's window is watched with a small Python helper (`linux/probe.py`) that talks to an X11 display through libX11 and
// libXtst, so a host needs nothing installed for it (a Wayland-only session is a separate run). Every read of the system goes
// through one injectable `proc` object, so the driver's logic is tested with canned answers.
// The clock is the system clock in epoch milliseconds. /proc gives a start time as clock ticks since boot; the boot time is
// worked out once from the uptime and kept, so a process's start time is the same in every snapshot (it is part of its identity).
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 4, 6.4.

import { spawn as nodeSpawn } from "node:child_process";
import { readdirSync, readFileSync, readlinkSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { spawnTerminal } from "./pty.mjs";
import { busyReason, createWatcher, endAll, execProgram, isNotQuiet, startLineHelper, waitGone } from "./watcher.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const PROBE = join(here, "linux", "probe.py");

/** Processes that must not be running when a run starts: another AgentMux, its server, and the agent CLIs it hosts. */
export const NOT_QUIET = ["agentmux", "agentmuxsrv", "agentmux-srv", "agentmux-launcher", "claude", "codex", "gemini", "agy", "opencode", "copilot", "hermes"];

/** Clock ticks a second in /proc (USER_HZ), 100 on every mainstream Linux build. */
const CLK_TCK = 100;

/** The real /proc: every read returns null when the process is gone or not readable by this user. */
export const realProc = {
    pids: () => readdirSync("/proc").filter((n) => /^\d+$/.test(n)).map(Number),
    read: (pid, file) => {
        try {
            return readFileSync(`/proc/${pid}/${file}`, "utf8");
        } catch {
            return null;
        }
    },
    /** A file of /proc ("stat"), or an absolute path ("/etc/os-release"). */
    readSystem: (file) => {
        try {
            return readFileSync(file.startsWith("/") ? file : `/proc/${file}`, "utf8");
        } catch {
            return null;
        }
    },
    exe: (pid) => {
        try {
            return readlinkSync(`/proc/${pid}/exe`);
        } catch {
            return null;
        }
    },
};

/** `pid (comm) S ppid ...` as { ppid, startTicks, comm }; null when it does not parse. comm may hold spaces and brackets, so the last ")" ends it. */
export function parseStat(text) {
    if (!text) return null;
    const close = text.lastIndexOf(")");
    const open = text.indexOf("(");
    if (open < 0 || close < open) return null;
    const rest = text.slice(close + 2).split(" ");
    const ppid = Number(rest[1]);
    const startTicks = Number(rest[19]);
    return Number.isFinite(ppid) && Number.isFinite(startTicks) ? { comm: text.slice(open + 1, close), ppid, startTicks } : null;
}

/** The Pss line of smaps_rollup in bytes; null when the file is missing or has none. */
export function parsePss(text) {
    const m = /^Pss:\s+(\d+) kB/m.exec(text ?? "");
    return m ? Number(m[1]) * 1024 : null;
}

/** The SwapPss line of smaps_rollup in bytes: the process's fair share of what was moved to swap; null when there is none. */
export function parseSwap(text) {
    const m = /^SwapPss:\s+(\d+) kB/m.exec(text ?? "");
    return m ? Number(m[1]) * 1024 : null;
}

/** The busy share of the processor between two readings of the first line of /proc/stat; null when they cannot be compared. */
export function busyBetween(before, after) {
    const sum = (line) => {
        const f = line.trim().split(/\s+/).slice(1, 9).map(Number);
        return { idle: (f[3] ?? 0) + (f[4] ?? 0), total: f.reduce((a, b) => a + b, 0) };
    };
    try {
        const a = sum(before);
        const b = sum(after);
        const total = b.total - a.total;
        return total > 0 ? Math.round((1 - (b.idle - a.idle) / total) * 1000) / 10 : null;
    } catch {
        return null;
    }
}

/** The driver. `proc` reads the system, `exec` runs programs, `kill(pid, signal)` signals one; `now` and `sleep` are the clock. */
export function createLinuxDriver({ proc = realProc, exec = execProgram, now = () => Date.now(), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), spawnProcess = nodeSpawn, notQuiet = NOT_QUIET, kill = (pid, signal) => process.kill(pid, signal), startHelper = null, writePids = (file, list) => writeFileSync(file, list.join("\n")) } = {}) {
    let bootMs = null;
    /** Epoch ms of boot, from the uptime at the first call and kept: the end of the tick is used so a start time is never earlier than it was. */
    const boot = () => (bootMs ??= Math.round(now() - Number(String(proc.readSystem("uptime")).split(" ")[0]) * 1000));

    const snapshot = async ({ memory = false } = {}) => {
        const out = [];
        const base = boot();
        for (const pid of proc.pids()) {
            const stat = parseStat(proc.read(pid, "stat"));
            if (!stat) continue; // gone already
            const exe = proc.exe(pid) ?? "";
            const row = { pid, ppid: stat.ppid, name: exe ? basename(exe.replace(/ \(deleted\)$/, "")) : stat.comm, exe, startedAt: base + Math.ceil(((stat.startTicks + 1) * 1000) / CLK_TCK) };
            if (memory) {
                const rollup = proc.read(pid, "smaps_rollup");
                row.privateBytes = parsePss(rollup);
                row.swapBytes = parseSwap(rollup); // beside the PSS, which leaves out what was moved to swap
            }
            out.push(row);
        }
        return out;
    };

    const watcher = createWatcher({
        now,
        sleep,
        writePids,
        startHelper: startHelper ?? (({ pidsFile, echo, evidenceDir }) => startLineHelper("python3", [PROBE, "watch", "--pids-file", pidsFile, ...(echo ? [] : ["--stop-after", "content"]), ...(evidenceDir ? ["--evidence-dir", evidenceDir] : [])])),
    });

    return {
        os: "linux",
        metric: "pss",
        now,
        sleep,

        async hostInfo(entry = {}) {
            const text = (file) => proc.readSystem(file) ?? "";
            const osRelease = /^PRETTY_NAME="?([^"\n]*)"?/m.exec(text("/etc/os-release"))?.[1] ?? "Linux";
            const cpuinfo = text("cpuinfo");
            let size = null;
            if (entry.displayWidth == null || entry.displayHeight == null) {
                try {
                    size = /(\d+)x(\d+)/.exec(await exec("python3", [PROBE, "size"]));
                } catch {
                    size = null; // no display from here: the hosts file says what it is
                }
            }
            return {
                id: entry.id ?? "linux-host",
                os: "linux",
                osBuild: `${osRelease}, kernel ${text("sys/kernel/osrelease").trim()}`,
                hardware: { cpu: /^model name\s*:\s*(.+)$/m.exec(cpuinfo)?.[1]?.trim() ?? "unknown", cores: (cpuinfo.match(/^processor\s*:/gm) ?? []).length, memoryMb: Math.round(Number(/^MemTotal:\s+(\d+) kB/m.exec(text("meminfo"))?.[1] ?? 0) / 1024) },
                display: { width: entry.displayWidth ?? (size ? Number(size[1]) : null), height: entry.displayHeight ?? (size ? Number(size[2]) : null), scale: entry.displayScale ?? 1 },
            };
        },

        /** Not quiet when a process of `notQuiet` is running, or the processor's average load over `seconds` is above `maxLoadPct`. */
        async quiesce({ seconds = 60, maxLoadPct = 10 } = {}) {
            const running = (await snapshot()).filter((p) => isNotQuiet(p.name, notQuiet));
            if (running.length > 0) return { ok: false, reason: `another agent or AgentMux process is running: ${[...new Set(running.map((p) => p.name))].join(", ")}` };
            const cpu = () => (proc.readSystem("stat") ?? "").split("\n")[0];
            const samples = [];
            let before = cpu();
            for (let i = 0; i < seconds; i++) {
                await sleep(1000);
                const after = cpu();
                const busy = busyBetween(before, after);
                if (busy != null) samples.push(busy);
                before = after;
            }
            const busy = busyReason(samples, maxLoadPct);
            return busy ? { ok: false, reason: busy, retry: true } : { ok: true, reason: null };
        },

        /** Runs the host's own cold-start step (`coldCommand`: a program and its arguments, set by the custodian), or throws when it has none. */
        async prepareCold(entry = {}) {
            const cmd = entry.coldCommand;
            if (!Array.isArray(cmd) || cmd.length === 0) throw new Error(`host ${entry.id ?? "?"} has no coldCommand (a snapshot restore or reboot step); a cold launch cannot be made`);
            await exec(cmd[0], cmd.slice(1), { timeoutMs: 30 * 60000 });
        },

        async spawn({ exe, args = [], cwd, env }) {
            const startedAt = now();
            const child = spawnProcess(exe, args, { cwd, env, stdio: "ignore", detached: true });
            await new Promise((resolve, reject) => {
                child.once("spawn", resolve);
                child.once("error", reject);
            });
            child.unref();
            return { pid: child.pid, startedAt };
        },

        /** Starts a command-line product in a pseudo-terminal: `{ pid, startedAt, terminal }` (see `spawnTerminal`). */
        spawnPty: ({ exe, args, cwd, env, rows, cols }) => spawnTerminal({ exe, args, cwd, env, rows, cols, now, sleep }),

        processSnapshot: snapshot,

        async memory(pids) {
            const byPid = {};
            for (const pid of pids) {
                const pss = parsePss(proc.read(pid, "smaps_rollup"));
                if (pss != null) byPid[pid] = pss;
            }
            return { bytes: Object.values(byPid).reduce((a, b) => a + b, 0), byPid, partial: pids.some((p) => !(p in byPid)) };
        },

        arm: (options) => watcher.arm(options),
        disarm: () => watcher.disarm(),
        firstWindow: (options) => watcher.firstWindow(options),
        firstContent: (options) => watcher.firstContent(options),
        firstEcho: (options) => watcher.firstEcho(options),

        /** Asks the given processes to quit (SIGTERM) and waits up to `waitMs` for them to leave; true when they did. */
        async quit(pids, waitMs = 15000) {
            for (const pid of pids) {
                try {
                    kill(pid, "SIGTERM");
                } catch {
                    // already gone
                }
            }
            return waitGone({ pids, snapshot, now, sleep, waitMs });
        },

        /** Ends the given processes, the deepest in the tree first, and waits until none of them is left. */
        async terminate(pids) {
            await endAll({
                pids,
                snapshot,
                sleep,
                kill: (ordered) => {
                    for (const pid of ordered) {
                        try {
                            kill(pid, "SIGKILL");
                        } catch {
                            // already gone
                        }
                    }
                },
            });
        },
    };
}
