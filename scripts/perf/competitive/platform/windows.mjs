// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Windows platform driver. It reads the machine through PowerShell and CIM and watches the product's window with a small
// helper script (`windows/probe.ps1`); every call to the system goes through one injectable `exec`, so the driver's logic is
// tested with canned answers. The headline memory number is the private working set, as Task Manager's Memory column shows it.
// The clock is the system clock in epoch milliseconds, the clock process start times come on, so both compare directly.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 4, 6.4.

import { execFile, spawn as nodeSpawn } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const PROBE = join(here, "windows", "probe.ps1");

/** Processes that must not be running when a run starts: another AgentMux, its server, and the agent CLIs it hosts. */
export const NOT_QUIET = ["agentmux", "agentmuxsrv", "agentmux-launcher", "claude", "codex", "gemini", "opencode", "copilot", "hermes"];

/** How long one helper call watches before the driver refreshes the process list and asks again. */
const SLICE_MS = 2000;

/** Runs a program and resolves with its output; rejects with its error text. The real system's answer, replaced in tests. */
export function execProgram(file, args, { timeoutMs = 60000 } = {}) {
    return new Promise((resolve, reject) => {
        execFile(file, args, { maxBuffer: 64 * 1024 * 1024, timeout: timeoutMs, windowsHide: true }, (err, stdout, stderr) => {
            if (err) reject(new Error(`${file}: ${stderr || err.message}`));
            else resolve(String(stdout));
        });
    });
}

const POWERSHELL = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass"];

const encoded = (script) => ["-EncodedCommand", Buffer.from(script, "utf16le").toString("base64")];
const asArray = (json) => {
    const text = String(json).trim();
    if (!text) return [];
    const value = JSON.parse(text);
    return Array.isArray(value) ? value : [value];
};

const SNAPSHOT = `Get-CimInstance Win32_Process | ForEach-Object {
  $made = 0; if ($_.CreationDate) { $made = [DateTimeOffset]::new($_.CreationDate).ToUnixTimeMilliseconds() }
  [pscustomobject]@{ pid = [int]$_.ProcessId; ppid = [int]$_.ParentProcessId; name = $_.Name; exe = $_.ExecutablePath; startedAt = $made }
} | ConvertTo-Json -Compress`;

const memoryQuery = (pids) =>
    `Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "${pids.map((p) => `IDProcess=${Number(p)}`).join(" OR ")}" | ForEach-Object { [pscustomobject]@{ pid = [int]$_.IDProcess; bytes = [double]$_.WorkingSetPrivate } } | ConvertTo-Json -Compress`;

const LOAD = `(Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor -Filter "Name='_Total'").PercentProcessorTime`;

const HOST = `$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$os = Get-CimInstance Win32_OperatingSystem
$sys = Get-CimInstance Win32_ComputerSystem
$video = Get-CimInstance Win32_VideoController | Where-Object { $_.CurrentHorizontalResolution } | Select-Object -First 1
[pscustomobject]@{ osBuild = "$($os.Caption) $($os.Version)"; cpu = $cpu.Name.Trim(); cores = [int]$sys.NumberOfLogicalProcessors; memoryMb = [math]::Round($sys.TotalPhysicalMemory / 1MB); width = [int]$video.CurrentHorizontalResolution; height = [int]$video.CurrentVerticalResolution } | ConvertTo-Json -Compress`;

/**
 * The driver. `exec(file, args, options)` runs a program and resolves with its output; `now` and `sleep` are the clock
 * (injected in tests); `hostId` names the host in the run files; `displayScale` is what the host's display is set to
 * (read from the hosts file, the system's own report of it varies with how the process was started).
 */
export function createWindowsDriver({ exec = execProgram, now = () => Date.now(), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), spawnProcess = nodeSpawn, notQuiet = NOT_QUIET, echoRegionTop = 0.7 } = {}) {
    let window = null;
    const run = (script, options) => exec("powershell.exe", [...POWERSHELL, ...encoded(script)], options);
    const snapshot = async () => asArray(await run(SNAPSHOT)).map((p) => ({ pid: p.pid, ppid: p.ppid, name: p.name ?? "", exe: p.exe ?? "", startedAt: p.startedAt }));
    const probe = async (args, timeoutMs) => {
        const out = await exec("powershell.exe", [...POWERSHELL, "-File", PROBE, ...args], { timeoutMs: timeoutMs + 30000 });
        return JSON.parse(String(out).trim().split("\n").pop());
    };

    return {
        os: "windows",
        metric: "private_working_set",
        now,
        sleep,

        async hostInfo(entry = {}) {
            const h = JSON.parse(String(await run(HOST)).trim());
            return {
                id: entry.id ?? "windows-host",
                os: "windows",
                osBuild: h.osBuild,
                hardware: { cpu: h.cpu, cores: h.cores, memoryMb: h.memoryMb },
                display: { width: entry.displayWidth ?? h.width, height: entry.displayHeight ?? h.height, scale: entry.displayScale ?? 1 },
            };
        },

        /** Not quiet when a process of `notQuiet` is running, or the processor stays busy over `seconds`. */
        async quiesce({ seconds = 60, maxLoadPct = 10 } = {}) {
            const running = (await snapshot()).filter((p) => notQuiet.includes(p.name.toLowerCase().replace(/\.exe$/, "")));
            if (running.length > 0) return { ok: false, reason: `another agent or AgentMux process is running: ${[...new Set(running.map((p) => p.name))].join(", ")}` };
            for (let i = 0; i < seconds; i += 5) {
                const load = Number(String(await run(LOAD)).trim());
                if (load > maxLoadPct) return { ok: false, reason: `the processor was ${load}% busy, above ${maxLoadPct}%` };
                await sleep(5000);
            }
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
            const child = spawnProcess(exe, args, { cwd, env, stdio: "ignore", windowsHide: false, detached: true });
            await new Promise((resolve, reject) => {
                child.once("spawn", resolve);
                child.once("error", reject);
            });
            child.unref();
            return { pid: child.pid, startedAt };
        },

        processSnapshot: snapshot,

        async memory(pids) {
            if (pids.length === 0) return { bytes: 0, byPid: {}, partial: false };
            const rows = asArray(await run(memoryQuery(pids)));
            const byPid = Object.fromEntries(rows.map((r) => [r.pid, r.bytes]));
            return { bytes: rows.reduce((sum, r) => sum + r.bytes, 0), byPid, partial: pids.some((p) => !(p in byPid)) };
        },

        /** The first visible top-level window of the tree with a client area, asked again with a fresh process list every slice. */
        async firstWindow({ pids, timeoutMs }) {
            const end = now() + timeoutMs;
            while (now() < end) {
                const list = await pids();
                if (list.length > 0) {
                    const r = await probe(["-Mode", "window", "-Pids", list.join(","), "-TimeoutMs", String(Math.min(SLICE_MS, end - now()))], SLICE_MS);
                    if (r.t != null) {
                        window = r.hwnd;
                        return r.t;
                    }
                } else await sleep(50);
            }
            return null;
        },

        /** The first frame whose picture differs from the window's first frame by more than a small share of its cells. */
        async firstContent({ timeoutMs }) {
            if (!window) return null;
            return (await probe(["-Mode", "content", "-Hwnd", String(window), "-TimeoutMs", String(timeoutMs)], timeoutMs)).t;
        },

        /** Types the marker character every 50 ms and waits for any cell of the lower part of the window, outside the ones that change by themselves, to change. */
        async firstEcho({ timeoutMs }) {
            if (!window) return null;
            return (await probe(["-Mode", "echo", "-Hwnd", String(window), "-TimeoutMs", String(timeoutMs), "-EchoRegionTop", String(echoRegionTop)], timeoutMs)).t;
        },

        /** Ends the given processes, the deepest in the tree first, and waits until none of them is left. */
        async terminate(pids) {
            const all = await snapshot();
            const byPid = new Map(all.map((p) => [p.pid, p]));
            const depth = (pid, n = 0) => (n > 50 || !byPid.has(pid) || !pids.includes(byPid.get(pid).ppid) ? n : depth(byPid.get(pid).ppid, n + 1));
            const ordered = [...pids].sort((a, b) => depth(b) - depth(a));
            if (ordered.length > 0) await run(`Stop-Process -Id ${ordered.map(Number).join(",")} -Force -ErrorAction SilentlyContinue`);
            for (let i = 0; i < 50; i++) {
                const left = (await snapshot()).filter((p) => pids.includes(p.pid));
                if (left.length === 0) return;
                await sleep(200);
            }
            throw new Error(`could not end: ${pids.join(", ")}`);
        },
    };
}
