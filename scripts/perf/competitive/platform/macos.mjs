// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The macOS platform driver. Processes, their start times (to the microsecond) and the headline memory number, the physical
// footprint (what Activity Monitor's Memory column shows, compressed memory included), come from one small helper program
// (`macos/probe.swift`) that the driver compiles once on the host and that also watches the product's window. Every call to the
// system goes through one injectable `exec`, so the driver's logic is tested with canned answers.
// The clock is the system clock in epoch milliseconds, the clock process start times come on, so both compare directly.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 4, 6.4.

import { spawn as nodeSpawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createWatcher, endAll, execProgram, startLineHelper, waitGone } from "./watcher.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const PROBE_SOURCE = join(here, "macos", "probe.swift");

/** Processes that must not be running when a run starts: another AgentMux, its server, and the agent CLIs it hosts (a helper process of one counts too). */
export const NOT_QUIET = ["agentmux", "agentmuxsrv", "agentmux-srv", "agentmux-launcher", "claude", "codex", "gemini", "opencode", "copilot", "hermes"];

const isNotQuiet = (name, list) => {
    const n = String(name).toLowerCase();
    return list.some((entry) => n === entry || n.startsWith(`${entry} `));
};

/**
 * Compiles the helper into a folder named by the source's hash (so a changed helper is a new build and an unchanged one is
 * built once per host) and returns its path. Needs the Xcode command line tools (`xcrun swiftc`).
 */
export async function buildHelper({ exec = execProgram, source = PROBE_SOURCE, root = tmpdir(), exists = existsSync } = {}) {
    const hash = createHash("sha1").update(readFileSync(source)).digest("hex").slice(0, 10);
    const dir = join(root, `competitive-probe-${hash}`);
    const out = join(dir, "probe");
    if (exists(out)) return out;
    mkdirSync(dir, { recursive: true });
    try {
        await exec("xcrun", ["swiftc", "-O", "-o", out, source], { timeoutMs: 10 * 60000 });
    } catch (e) {
        throw new Error(`the macOS helper could not be built (the Xcode command line tools are needed: xcode-select --install): ${e.message}`.slice(0, 600));
    }
    return out;
}

const HOST = `printf 'product=%s\\nversion=%s\\nbuild=%s\\ncpu=%s\\ncores=%s\\nmemory=%s\\n' "$(sw_vers -productName)" "$(sw_vers -productVersion)" "$(sw_vers -buildVersion)" "$(sysctl -n machdep.cpu.brand_string)" "$(sysctl -n hw.logicalcpu)" "$(sysctl -n hw.memsize)"
printf 'display=%s\\n' "$(system_profiler SPDisplaysDataType 2>/dev/null | grep -m1 Resolution)"`;

/** The processor's busy share in each second, from `top`'s own lines ("CPU usage: 3.1% user, 5.0% sys, 91.9% idle"); the first line of `top -l` covers the time since boot and is not a sample. */
export function loadFromTop(text) {
    const idle = [...String(text).matchAll(/CPU usage:.*?([\d.]+)% idle/g)].map((m) => Number(m[1]));
    return idle.slice(1).map((v) => Math.round((100 - v) * 10) / 10);
}

/**
 * The driver. `exec(file, args, options)` runs a program and resolves with its output; `now` and `sleep` are the clock
 * (injected in tests); `ensureHelper()` gives the path of the compiled helper.
 */
export function createMacosDriver({ exec = execProgram, now = () => Date.now(), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), spawnProcess = nodeSpawn, notQuiet = NOT_QUIET, ensureHelper = null, startHelper = null, writePids = (file, list) => writeFileSync(file, list.join("\n")) } = {}) {
    let helperPath = null;
    const helper = async () => (helperPath ??= await (ensureHelper ?? (() => buildHelper({ exec })))());
    const probe = async (args, options) => exec(await helper(), args, options);
    const asArray = (text) => {
        const t = String(text).trim();
        return t ? JSON.parse(t) : [];
    };
    const snapshot = async ({ memory = false } = {}) =>
        asArray(await probe(memory ? ["list", "--memory"] : ["list"])).map((p) => ({ pid: p.pid, ppid: p.ppid, name: p.name ?? "", exe: p.exe ?? "", startedAt: p.startedAt, ...(memory ? { privateBytes: p.privateBytes ?? null } : {}) }));

    const watcher = createWatcher({
        now,
        sleep,
        writePids,
        beforeReady: helper,
        startHelper: startHelper ?? (({ pidsFile, echo, evidenceDir }) => startLineHelper(helperPath, ["watch", "--pids-file", pidsFile, ...(echo ? [] : ["--stop-after", "content"]), ...(evidenceDir ? ["--evidence-dir", evidenceDir] : [])], { windowsHide: false })),
    });
    const signal = (name, pids) => exec("/bin/sh", ["-c", `kill -${name} ${pids.map(Number).join(" ")} 2>/dev/null; true`]);

    return {
        os: "macos",
        metric: "physical_footprint",
        now,
        sleep,

        async hostInfo(entry = {}) {
            const kv = Object.fromEntries(
                String(await exec("/bin/sh", ["-c", HOST]))
                    .split("\n")
                    .map((l) => l.trim())
                    .filter(Boolean)
                    .map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]),
            );
            const screen = /(\d+)\s*x\s*(\d+)/.exec(kv.display ?? "");
            return {
                id: entry.id ?? "macos-host",
                os: "macos",
                osBuild: `${kv.product} ${kv.version} (${kv.build})`,
                hardware: { cpu: kv.cpu, cores: Number(kv.cores), memoryMb: Math.round(Number(kv.memory) / (1024 * 1024)) },
                display: { width: entry.displayWidth ?? (screen ? Number(screen[1]) : null), height: entry.displayHeight ?? (screen ? Number(screen[2]) : null), scale: entry.displayScale ?? 1 },
            };
        },

        /** Not quiet when a process of `notQuiet` is running, or the processor's average load over `seconds` is above `maxLoadPct`. */
        async quiesce({ seconds = 60, maxLoadPct = 10 } = {}) {
            const running = (await snapshot()).filter((p) => isNotQuiet(p.name, notQuiet));
            if (running.length > 0) return { ok: false, reason: `another agent or AgentMux process is running: ${[...new Set(running.map((p) => p.name))].join(", ")}` };
            const samples = loadFromTop(await exec("top", ["-l", String(Number(seconds) + 1), "-n", "0", "-s", "1"], { timeoutMs: (seconds + 120) * 1000 }));
            const mean = samples.reduce((sum, v) => sum + v, 0) / Math.max(1, samples.length);
            if (samples.length === 0 || mean > maxLoadPct) return { ok: false, reason: `the processor averaged ${mean.toFixed(1)}% busy over ${samples.length} s (peak ${Math.max(0, ...samples)}%), above ${maxLoadPct}%` };
            return { ok: true, reason: null };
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
            watcher.seed([child.pid]); // the helper knows the launched process at once, not after the tree's first full process list
            return { pid: child.pid, startedAt };
        },

        processSnapshot: snapshot,

        async memory(pids) {
            if (pids.length === 0) return { bytes: 0, byPid: {}, partial: false };
            const rows = asArray(await probe(["mem", ...pids.map(Number)]));
            const read = rows.filter((r) => typeof r.bytes === "number");
            const byPid = Object.fromEntries(read.map((r) => [r.pid, r.bytes]));
            return { bytes: read.reduce((sum, r) => sum + r.bytes, 0), byPid, partial: pids.some((p) => !(p in byPid)) };
        },

        /** Compiles the helper if needed, starts it and waits until it is ready, before the product is launched (see `createWatcher`); `disarm` ends it. */
        arm: (options) => watcher.arm(options),
        disarm: () => watcher.disarm(),
        firstWindow: (options) => watcher.firstWindow(options),
        firstContent: (options) => watcher.firstContent(options),
        firstEcho: (options) => watcher.firstEcho(options),

        /** Asks the given processes to quit (SIGTERM, which Cocoa and Chromium apps treat as a quit) and waits up to `waitMs` for them to leave; true when they did. */
        async quit(pids, waitMs = 15000) {
            await signal("TERM", pids);
            return waitGone({ pids, snapshot, now, sleep, waitMs });
        },

        /** Ends the given processes, the deepest in the tree first, and waits until none of them is left. */
        async terminate(pids) {
            await endAll({ pids, snapshot, sleep, kill: (ordered) => signal("KILL", ordered) });
        },
    };
}
