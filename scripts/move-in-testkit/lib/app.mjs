// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Finding and starting the clean build for a Move in test kit run: discovery file, CDP port, process
// ownership (record every spawned PID, stop only recorded PIDs) and app-log capture with planted values
// scrubbed.

import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { isPidAlive, terminatePid } from "./adapters.mjs";
import { SetupError } from "./profile.mjs";

const DISCOVERY_FILES = ["authkey.dev", "instance.json"];

function walkDiscovery(root, depth, out) {
    if (depth < 0 || !fs.existsSync(root)) return out;
    let entries;
    try {
        entries = fs.readdirSync(root, { withFileTypes: true });
    } catch {
        return out;
    }
    for (const entry of entries) {
        const full = path.join(root, entry.name);
        if (entry.isFile() && DISCOVERY_FILES.includes(entry.name)) out.push(full);
        else if (entry.isDirectory()) walkDiscovery(full, depth - 1, out);
    }
    return out;
}

/** Live instances published under an AgentMux data root (`<home>/.agentmux`), newest first. */
export function readDiscovery(root, { alive = isPidAlive } = {}) {
    const found = [];
    for (const file of walkDiscovery(root, 5, [])) {
        let parsed;
        let stat;
        try {
            parsed = JSON.parse(fs.readFileSync(file, "utf8"));
            stat = fs.statSync(file);
        } catch {
            continue;
        }
        if (!parsed || !Number.isInteger(parsed.host_pid) || !alive(parsed.host_pid)) continue;
        if (!Number.isInteger(parsed.debug_port) || parsed.debug_port <= 0) continue;
        found.push({
            file,
            hostPid: parsed.host_pid,
            debugPort: parsed.debug_port,
            webEndpoint: parsed.web_endpoint ?? null,
            wsEndpoint: parsed.ws_endpoint ?? null,
            dataDir: parsed.data_dir ?? "",
            instance: parsed.instance ?? "",
            version: parsed.version ?? null,
            mtimeMs: stat.mtimeMs,
            isDev: path.basename(file) === "authkey.dev",
        });
    }
    found.sort((a, b) => b.mtimeMs - a.mtimeMs);
    return found;
}

export async function waitForDiscovery({ root, sinceMs = 0, timeoutMs = 90000, pollMs = 250, alive = isPidAlive, sleep = defaultSleep } = {}) {
    const deadline = Date.now() + timeoutMs;
    let seen = null;
    while (Date.now() < deadline) {
        const live = readDiscovery(root, { alive }).filter((entry) => entry.mtimeMs >= sinceMs - 2000);
        if (live.length > 0) return live[0];
        seen = live;
        await sleep(pollMs);
    }
    throw new SetupError(`no AgentMux discovery file under ${root} within ${timeoutMs} ms`, {
        exitCode: 2,
        details: { root, timeoutMs, seen },
    });
}

function defaultSleep(ms) {
    return new Promise((resolve) => setTimeout(resolve, ms));
}

async function listCdpTargets(port, fetchImpl = fetch) {
    for (const route of ["/json/list", "/json"]) {
        try {
            const res = await fetchImpl(`http://127.0.0.1:${port}${route}`);
            if (!res.ok) continue;
            const body = await res.json();
            if (Array.isArray(body) && body.length > 0) return body;
        } catch {
            // not listening yet
        }
    }
    return null;
}

export async function waitForCdp({ port, timeoutMs = 60000, pollMs = 250, fetchImpl = fetch, sleep = defaultSleep } = {}) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
        const targets = await listCdpTargets(port, fetchImpl);
        if (targets) return targets;
        await sleep(pollMs);
    }
    throw new SetupError(`CDP port ${port} did not answer /json/list within ${timeoutMs} ms`, {
        exitCode: 2,
        details: { port },
    });
}

export function pickMainTarget(targets) {
    const pages = targets.filter((t) => t.type === "page" && t.webSocketDebuggerUrl);
    return pages.find((t) => String(t.url || "").includes("window_transparent=0")) ?? pages[0] ?? null;
}

/** Confirm the CDP target serves this instance's own frontend (the endpoint port matches). */
export function verifyCdpOwnership(targets, discovery) {
    const main = pickMainTarget(targets);
    if (!main) return { ok: false, reason: "no page target with a debugger websocket" };
    if (!discovery?.webEndpoint) return { ok: true, target: main };
    const match = String(discovery.webEndpoint).match(/:(\d+)(?:\/|$)/);
    const port = match ? match[1] : null;
    if (port && !String(main.url || "").includes(`:${port}`)) {
        return { ok: false, reason: `CDP target does not serve the instance frontend (expected :${port})`, target: main };
    }
    return { ok: true, target: main };
}

export function spawnApp(plan, { logPath, detach = true } = {}) {
    fs.mkdirSync(path.dirname(logPath), { recursive: true });
    const logFd = fs.openSync(logPath, "a");
    const child = spawn(plan.command, plan.args, {
        cwd: plan.cwd,
        env: plan.env,
        detached: detach,
        stdio: ["ignore", logFd, logFd],
        windowsHide: true,
    });
    child.unref();
    return { pid: child.pid ?? null, logPath };
}

export function pidsPath(runDir) {
    return path.join(path.resolve(runDir), "pids.json");
}

export function recordPid(runDir, pid, meta = {}) {
    if (!Number.isInteger(pid) || pid <= 0) return;
    const file = pidsPath(runDir);
    let list = [];
    try {
        const parsed = JSON.parse(fs.readFileSync(file, "utf8"));
        list = Array.isArray(parsed.pids) ? parsed.pids : [];
    } catch {
        list = [];
    }
    if (!list.some((entry) => entry.pid === pid)) list.push({ pid, ...meta, recordedAt: new Date().toISOString() });
    fs.writeFileSync(file, JSON.stringify({ pids: list }, null, 2) + "\n");
}

export function readRecordedPids(runDir) {
    try {
        const parsed = JSON.parse(fs.readFileSync(pidsPath(runDir), "utf8"));
        return Array.isArray(parsed.pids) ? parsed.pids : [];
    } catch {
        return [];
    }
}

/** Stop every recorded PID (reverse order), only those PIDs and their own child tree. */
export async function stopRecordedPids(runDir, { platform = process.platform, terminate = terminatePid } = {}) {
    const list = readRecordedPids(runDir);
    const results = [];
    for (const entry of [...list].reverse()) {
        results.push({ ...(await terminate(entry.pid, { platform })), kind: entry.kind ?? "process" });
    }
    return results;
}

function tailText(file, lines) {
    let text = "";
    try {
        const data = fs.readFileSync(file);
        text = data.length > 512 * 1024 ? data.subarray(data.length - 512 * 1024).toString("utf8") : data.toString("utf8");
    } catch {
        return "";
    }
    const all = text.split(/\r?\n/);
    return all.slice(Math.max(0, all.length - lines)).join("\n");
}

function findLogFiles(root, depth, out) {
    if (depth < 0 || !fs.existsSync(root)) return out;
    let entries;
    try {
        entries = fs.readdirSync(root, { withFileTypes: true });
    } catch {
        return out;
    }
    for (const entry of entries) {
        const full = path.join(root, entry.name);
        if (entry.isDirectory()) findLogFiles(full, depth - 1, out);
        else if (entry.isFile() && /\.log$/i.test(entry.name)) {
            try {
                out.push({ path: full, size: fs.statSync(full).size, mtimeMs: fs.statSync(full).mtimeMs });
            } catch {
                // vanished
            }
        }
    }
    return out;
}

/**
 * Copy tails of the app's log files into `<runDir>/logs/` (path and tail, no credential-shaped planted
 * values). Returns the manifest for the report's artifact list; absolute paths are local-only.
 */
export function collectAppLogs({ home, runDir, lines = 200, redactValues = [] } = {}) {
    const logsDir = path.join(path.resolve(runDir), "logs");
    fs.mkdirSync(logsDir, { recursive: true });
    const root = path.join(path.resolve(home), ".agentmux");
    const files = findLogFiles(root, 5, []).sort((a, b) => b.mtimeMs - a.mtimeMs).slice(0, 12);
    const manifest = [];
    files.forEach((file, index) => {
        let tail = tailText(file.path, lines);
        for (const value of redactValues) {
            if (value) tail = tail.split(value).join("[withheld]");
        }
        const rel = path.relative(root, file.path).replace(/[\\/]+/g, "-").replace(/[^A-Za-z0-9._-]/g, "_");
        const artifact = path.join(logsDir, `${String(index).padStart(2, "0")}-${rel}`);
        fs.writeFileSync(artifact, tail + (tail.endsWith("\n") ? "" : "\n"));
        manifest.push({
            source: path.join("<home>", ".agentmux", path.relative(root, file.path).replace(/\\/g, "/")),
            artifact: path.relative(path.resolve(runDir), artifact).replace(/\\/g, "/"),
            bytes: fs.statSync(artifact).size,
            lines: tail.split(/\r?\n/).length,
        });
    });
    return manifest;
}

/** Scan captured app log tails for a test-mode hint (`test window mode`). */
export function scanFirstLaunchLogs(manifest, runDir) {
    for (const entry of manifest) {
        try {
            const text = fs.readFileSync(path.join(path.resolve(runDir), entry.artifact), "utf8");
            if (/test window mode/i.test(text)) return { testWindowModeLogged: true, artifact: entry.artifact };
        } catch {
            // ignored
        }
    }
    return { testWindowModeLogged: false, note: "test window mode line not found in captured logs (platform may not log it)" };
}
