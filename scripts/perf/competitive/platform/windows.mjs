// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Windows platform driver. It reads the machine through PowerShell and CIM and watches the product's window with a small
// helper script (`windows/probe.ps1`); every call to the system goes through one injectable `exec`, so the driver's logic is
// tested with canned answers. The headline memory number is the private working set, as Task Manager's Memory column shows it.
// The clock is the system clock in epoch milliseconds, the clock process start times come on, so both compare directly.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 4, 6.4.

import { spawn as nodeSpawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createWatcher, endAll, execProgram, startLineHelper, waitGone } from "./watcher.mjs";

export { execProgram };

const POWERSHELL = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass"];
const here = dirname(fileURLToPath(import.meta.url));
const PROBE = join(here, "windows", "probe.ps1");

/** Processes that must not be running when a run starts: another AgentMux, its server, and the agent CLIs it hosts. */
export const NOT_QUIET = ["agentmux", "agentmuxsrv", "agentmux-launcher", "claude", "codex", "gemini", "agy", "opencode", "copilot", "hermes"];

/** The real helper: `powershell -File probe.ps1`, one JSON event per line of its output. */
function startProbe({ pidsFile, echo = true, evidenceDir = null }) {
    const extra = [...(echo ? [] : ["-StopAfter", "content"]), ...(evidenceDir ? ["-EvidenceDir", evidenceDir] : [])];
    return startLineHelper("powershell.exe", [...POWERSHELL, "-File", PROBE, "-PidsFile", pidsFile, ...extra]);
}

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

/**
 * Every process with its private bytes (committed private memory, the headline number: the system's trimming of an idle process does
 * not change it) and its private working set (recorded beside it), from one process start: a sample is one read instead of two.
 */
const SNAPSHOT_WITH_MEMORY = `$private = @{}; $resident = @{}
Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | ForEach-Object { $private[[int]$_.IDProcess] = [double]$_.PrivateBytes; $resident[[int]$_.IDProcess] = [double]$_.WorkingSetPrivate }
Get-CimInstance Win32_Process | ForEach-Object {
  $made = 0; if ($_.CreationDate) { $made = [DateTimeOffset]::new($_.CreationDate).ToUnixTimeMilliseconds() }
  [pscustomobject]@{ pid = [int]$_.ProcessId; ppid = [int]$_.ParentProcessId; name = $_.Name; exe = $_.ExecutablePath; startedAt = $made; privateBytes = $private[[int]$_.ProcessId]; workingSetBytes = $resident[[int]$_.ProcessId] }
} | ConvertTo-Json -Compress`;

const memoryQuery = (pids) =>
    `Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "${pids.map((p) => `IDProcess=${Number(p)}`).join(" OR ")}" | ForEach-Object { [pscustomobject]@{ pid = [int]$_.IDProcess; bytes = [double]$_.PrivateBytes } } | ConvertTo-Json -Compress`;

/**
 * The processor load once a second for `seconds`, from one resident PowerShell process, as a JSON array. A new process per sample
 * measures its own start-up (a PowerShell and WMI start costs far more than the 10% the check allows), so the counter is read
 * inside one process, after a priming read and a pause that let that start-up settle.
 */
const loadSamples = (seconds) => `$c = New-Object System.Diagnostics.PerformanceCounter("Processor", "% Processor Time", "_Total")
[void]$c.NextValue(); Start-Sleep -Seconds 2
@(1..${Number(seconds)} | ForEach-Object { Start-Sleep -Seconds 1; [math]::Round($c.NextValue(), 1) }) | ConvertTo-Json -Compress`;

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
export function createWindowsDriver({ exec = execProgram, now = () => Date.now(), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), spawnProcess = nodeSpawn, notQuiet = NOT_QUIET, startHelper = startProbe, writePids = (file, list) => writeFileSync(file, list.join("\n")) } = {}) {
    const run = (script, options) => exec("powershell.exe", [...POWERSHELL, ...encoded(script)], options);
    const snapshot = async ({ memory = false } = {}) =>
        asArray(await run(memory ? SNAPSHOT_WITH_MEMORY : SNAPSHOT)).map((p) => ({ pid: p.pid, ppid: p.ppid, name: p.name ?? "", exe: p.exe ?? "", startedAt: p.startedAt, ...(memory ? { privateBytes: p.privateBytes ?? null, workingSetBytes: p.workingSetBytes ?? null } : {}) }));
    const watcher = createWatcher({ now, sleep, startHelper, writePids });

    return {
        os: "windows",
        metric: "private_bytes",
        t3Rule: "start-screen-complete", // the third marker types nothing here: see windows/probe.ps1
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

        /** Not quiet when a process of `notQuiet` is running, or the processor's average load over `seconds` is above `maxLoadPct`. */
        async quiesce({ seconds = 60, maxLoadPct = 10 } = {}) {
            const running = (await snapshot()).filter((p) => notQuiet.includes(p.name.toLowerCase().replace(/\.exe$/, "")));
            if (running.length > 0) return { ok: false, reason: `another agent or AgentMux process is running: ${[...new Set(running.map((p) => p.name))].join(", ")}` };
            const samples = asArray(await run(loadSamples(seconds), { timeoutMs: (seconds + 120) * 1000 })).map(Number);
            const mean = samples.reduce((sum, v) => sum + v, 0) / Math.max(1, samples.length);
            if (samples.length === 0 || mean > maxLoadPct) return { ok: false, reason: `the processor averaged ${mean.toFixed(1)}% busy over ${samples.length} s (peak ${Math.max(0, ...samples)}%), above ${maxLoadPct}%`, retry: true };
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
            watcher.seed([child.pid]); // the helper knows the launched process at once, not after the tree's first full process list
            return { pid: child.pid, startedAt };
        },

        processSnapshot: snapshot,

        async memory(pids) {
            if (pids.length === 0) return { bytes: 0, byPid: {}, partial: false };
            const rows = asArray(await run(memoryQuery(pids)));
            const byPid = Object.fromEntries(rows.map((r) => [r.pid, r.bytes]));
            return { bytes: rows.reduce((sum, r) => sum + r.bytes, 0), byPid, partial: pids.some((p) => !(p in byPid)) };
        },

        /** Starts the screen helper before the product is launched (see `createWatcher`); `disarm` ends it. */
        arm: (options) => watcher.arm(options),
        disarm: () => watcher.disarm(),
        firstWindow: (options) => watcher.firstWindow(options),
        firstContent: (options) => watcher.firstContent(options),
        firstEcho: (options) => watcher.firstEcho(options),
        echoNote: () => watcher.echoNote(),

        // `exit 0` in the next two: PowerShell exits 1, with no text, for a process that has gone meanwhile, as Warp's helper shells do.
        /** Asks the windows of the given processes to close, and waits up to `waitMs` for the processes to leave; true when they did. */
        async quit(pids, waitMs = 15000) {
            await run(`Get-Process -Id ${pids.map(Number).join(",")} -ErrorAction SilentlyContinue | ForEach-Object { [void]$_.CloseMainWindow() }; exit 0`);
            return waitGone({ pids, snapshot, now, sleep, waitMs });
        },

        /** Ends the given processes, the deepest in the tree first, and waits until none of them is left. */
        async terminate(pids) {
            await endAll({ pids, snapshot, sleep, kill: (ordered) => run(`Stop-Process -Id ${ordered.map(Number).join(",")} -Force -ErrorAction SilentlyContinue; exit 0`) });
        },
    };
}
