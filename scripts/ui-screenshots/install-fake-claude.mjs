#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Installs the scripted stand-in for Claude Code (fake-claude/cli.mjs) as the
// Claude CLI of a capture instance — see
// docs/specs/SPEC_UI_MANUAL_SCREENSHOT_TOOLING_2026_09_19.md §10.
//
//   node scripts/ui-screenshots/install-fake-claude.mjs --home <AGENTMUX_HOME_OVERRIDE dir>
//        [--script <conversation.json>] [--version <pin>]
//
// srv looks for a provider's CLI in `<home>/shared/cli/<provider>/<pinned
// version>/` and uses it only when that folder is marked complete; this writes
// an npm-style shim there, the script beside it, and the marker. It refuses a
// --home that is the real ~/.agentmux: the stand-in must never replace the
// machine's own Claude Code.

import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, readlinkSync, realpathSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const BASELINE_PATH = "crates/srv-core/src/backend/toolchain/baseline.json";
const PROVIDER_TABLE_PATH = "crates/srv-core/src/backend/providers/claude.rs";
const BASELINE = join(here, "..", "..", BASELINE_PATH);
export const COMPLETE_MARKER = ".agentmux-install-complete";
const PACKAGE_DIR = "agentmux-fake-claude";

/** Claude's pinned version, read from the file every pin is written in. */
export function pinnedClaudeVersion(source = readFileSync(BASELINE, "utf8")) {
    const version = JSON.parse(source).providers?.claude?.version;
    if (!version) throw new Error(`couldn't find Claude's version in ${BASELINE_PATH}`);
    return version;
}

/** Claude's pin in any revision's source, given `read(path)`: the baseline, or, in a revision from before it, the
 *  `pinned_version` after `npm_package: "@anthropic-ai/claude-code"` in srv's provider table. */
export function claudePinOfSource(read) {
    let baseline = null;
    try {
        baseline = read(BASELINE_PATH);
    } catch {
        // An older revision: it has no baseline.
    }
    if (baseline != null) return pinnedClaudeVersion(baseline);
    const source = read(PROVIDER_TABLE_PATH);
    const at = source.indexOf('npm_package: "@anthropic-ai/claude-code"');
    const m = at >= 0 ? /pinned_version:\s*"([^"]+)"/.exec(source.slice(at)) : null;
    if (!m) throw new Error(`couldn't find Claude's pinned_version in ${PROVIDER_TABLE_PATH}`);
    return m[1];
}

const CLAUDE_PACKAGE = Buffer.from("@anthropic-ai/claude-code");
const SKIP_DIRS = new Set(["cef-cache", "node_modules", "logs", "Cache", "Code Cache", "GPUCache"]);

const PIN_MARK = Buffer.from("agentmux-claude-pin=");

/** The Claude pin in an srv build: what follows the mark, or, in a build from before the mark, what is stored next to
 *  the package name (a release kept the two adjacent; a few non-digits between them are skipped). */
export function claudePinInImage(image) {
    const bytes = Buffer.isBuffer(image) ? image : Buffer.from(image);
    const mark = bytes.indexOf(PIN_MARK);
    if (mark >= 0) {
        const after = bytes.subarray(mark + PIN_MARK.length, mark + PIN_MARK.length + 48).toString("latin1");
        const marked = /^(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.]+)?);/.exec(after);
        if (marked) return marked[1];
    }
    const at = bytes.indexOf(CLAUDE_PACKAGE);
    if (at < 0) return null;
    const tail = bytes.subarray(at + CLAUDE_PACKAGE.length, at + CLAUDE_PACKAGE.length + 48).toString("latin1");
    const match = /^[^\d]{0,4}(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.]+)?)/.exec(tail);
    return match ? match[1] : null;
}

/** Host pids published under `home` (the capture instance's discovery file).
 *  Heavy caches are not walked. Only the pid is kept. */
export function discoveryHostPids(home, fs = { readdirSync, readFileSync }) {
    const pids = [];
    const walk = (dir, depth) => {
        if (depth > 8) return;
        let entries;
        try {
            entries = fs.readdirSync(dir, { withFileTypes: true });
        } catch {
            return;
        }
        for (const ent of entries) {
            if (ent.isSymbolicLink?.()) continue;
            const path = join(dir, ent.name);
            if (ent.isDirectory()) {
                if (!SKIP_DIRS.has(ent.name)) walk(path, depth + 1);
                continue;
            }
            if (ent.name !== "instance.json" && ent.name !== "authkey.dev") continue;
            let text;
            try {
                text = fs.readFileSync(path, "utf8");
            } catch {
                continue;
            }
            try {
                const pid = JSON.parse(text).host_pid;
                if (Number.isInteger(pid) && pid > 0) pids.push(pid);
            } catch {
                // not a discovery file
            }
        }
    };
    walk(home, 0);
    return pids;
}

/** The srv binary launched with `hostPid`: a sibling under the AgentMux
 *  launcher, or a child of the host. Another launcher's srv is left alone. */
export function srvExeForHost(processes, hostPid) {
    const byPid = new Map();
    const children = new Map();
    for (const proc of processes) {
        byPid.set(proc.pid, proc);
        const list = children.get(proc.ppid);
        if (list) list.push(proc);
        else children.set(proc.ppid, [proc]);
    }
    const host = byPid.get(hostPid);
    if (!host) return null;
    const parent = byPid.get(host.ppid);
    const root = parent && /agentmux/i.test(basename(parent.exe || "")) ? parent.pid : hostPid;
    const stack = [...(children.get(root) ?? [])];
    const seen = new Set([root]);
    while (stack.length) {
        const proc = stack.pop();
        if (seen.has(proc.pid)) continue;
        seen.add(proc.pid);
        if (/agentmux-srv/i.test(basename(proc.exe || ""))) return proc.exe;
        for (const child of children.get(proc.pid) ?? []) stack.push(child);
    }
    return null;
}

function listProcessesWindows() {
    const out = execFileSync(
        "powershell.exe",
        ["-NoProfile", "-NonInteractive", "-Command", "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,ExecutablePath | ConvertTo-Json -Compress"],
        { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 }
    );
    const parsed = JSON.parse(out.replace(/^\uFEFF/, "") || "[]");
    const rows = Array.isArray(parsed) ? parsed : parsed ? [parsed] : [];
    return rows.map((row) => ({ pid: row.ProcessId, ppid: row.ParentProcessId, exe: row.ExecutablePath || "" }));
}

function listProcessesLinux() {
    const out = [];
    for (const name of readdirSync("/proc")) {
        if (!/^\d+$/.test(name)) continue;
        const pid = Number(name);
        let ppid = 0;
        let exe = "";
        try {
            const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
            const rest = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
            ppid = Number(rest[1]);
        } catch {
            continue;
        }
        try {
            exe = readlinkSync(`/proc/${pid}/exe`);
        } catch {
            exe = "";
        }
        out.push({ pid, ppid, exe });
    }
    return out;
}

function listProcessesDarwin() {
    const out = execFileSync("ps", ["-ax", "-o", "pid=,ppid=,command="], { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 });
    return out
        .split("\n")
        .map((line) => {
            const match = /^\s*(\d+)\s+(\d+)\s+(\S+)/.exec(line);
            return match ? { pid: Number(match[1]), ppid: Number(match[2]), exe: match[3] } : null;
        })
        .filter(Boolean);
}

function listProcesses() {
    if (process.platform === "win32") return listProcessesWindows();
    if (process.platform === "linux") return listProcessesLinux();
    if (process.platform === "darwin") return listProcessesDarwin();
    throw new Error(`can't list processes on ${process.platform}`);
}

function pinUnknown(home, checkout, why) {
    return new Error(`${why} under ${home}. This checkout pins Claude ${checkout}. Run the scripts from the release's own tag.`);
}

const pinByHome = new Map();

/**
 * The Claude version the running app at `home` pins, read from that app's srv.
 * `deps` replaces the process list, the discovery walk and the image read in tests.
 * A second call for the same home, with no `deps`, reuses the first answer.
 */
export function appClaudePin(home, deps = {}) {
    const useCache = deps.listProcesses == null && deps.hostPids == null && deps.readImage == null && deps.checkoutPin == null;
    const key = resolve(home);
    if (useCache && pinByHome.has(key)) return pinByHome.get(key);
    const checkout = deps.checkoutPin ?? pinnedClaudeVersion();
    const processes = (deps.listProcesses ?? listProcesses)();
    const alive = new Set(processes.map((proc) => proc.pid));
    const pids = (deps.hostPids ?? discoveryHostPids)(home).filter((pid) => alive.has(pid));
    if (pids.length === 0) throw pinUnknown(home, checkout, "no running capture instance");
    const readImage = deps.readImage ?? readFileSync;
    const pins = [];
    for (const pid of pids) {
        const exe = srvExeForHost(processes, pid);
        if (!exe) continue;
        let image;
        try {
            image = readImage(exe);
        } catch {
            continue;
        }
        const pin = claudePinInImage(image);
        if (pin) pins.push(pin);
    }
    const unique = [...new Set(pins)];
    if (unique.length === 1) {
        if (useCache) pinByHome.set(key, unique[0]);
        return unique[0];
    }
    if (unique.length > 1) {
        throw new Error(`capture instances under ${home} pin Claude ${unique.join(" and ")}; this checkout pins ${checkout}. Point the capture at one instance.`);
    }
    throw pinUnknown(home, checkout, "the running instance has no Claude pin in its srv");
}

/** The npm-style Windows shim srv parses (crates/common/src/cli.rs): it runs
 *  `node <script>` for a line with `%dp0%\…\x.mjs" %*`. */
export function windowsShim() {
    return [
        "@ECHO off",
        "SETLOCAL",
        "SET dp0=%~dp0",
        'SET "_prog=node"',
        `"%_prog%" "%dp0%\\..\\${PACKAGE_DIR}\\cli.mjs" %*`,
        "",
    ].join("\r\n");
}

export function posixShim() {
    return ['#!/bin/sh', `exec node "$(dirname "$0")/../${PACKAGE_DIR}/cli.mjs" "$@"`, ""].join("\n");
}

/** Why `home` mustn't be used, or null: it's the machine's own data folder,
 *  by its path or through a symlink or junction. Paths that exist are
 *  resolved first, so an alias of the real folder is refused too (Codex on
 *  #4667). A path that exists but can't be resolved (`realpathSync.native` throws
 *  UNKNOWN on a Windows junction on some hosts) is refused, not compared as
 *  written: its written form is the alias. `resolvers` are tried in order. */
export function homeProblem(home, realHome = join(homedir(), ".agentmux"), resolvers = [realpathSync.native, realpathSync]) {
    const real = (p) => {
        let absent = true;
        for (const resolveReal of resolvers) {
            try {
                return resolveReal(p);
            } catch (err) {
                absent &&= err.code === "ENOENT" || err.code === "ENOTDIR";
            }
        }
        // Nothing there yet: it can't be an alias of a folder that is.
        return absent ? resolve(p) : null;
    };
    const norm = (p) => real(p)?.replace(/\\/g, "/").replace(/\/+$/, "").toLowerCase();
    const [a, b] = [norm(home), norm(realHome)];
    if (a === undefined || b === undefined) return "it can't be told apart from this machine's own ~/.agentmux";
    return a === b ? "it is this machine's own ~/.agentmux" : null;
}

/**
 * Installs the stand-in into `home`'s CLI folder; returns that folder. `version` is the Claude version the instance's
 * srv pins: this checkout's by default, but a build made earlier pins an older one and looks for the stand-in there.
 */
export function installFakeClaude(home, script = join(here, "fake-claude", "conversation.json"), version = pinnedClaudeVersion()) {
    const problem = homeProblem(home);
    if (problem) throw new Error(`${home}: ${problem}; use a capture instance's own data folder`);
    if (!existsSync(join(home, "shared"))) throw new Error(`no shared folder under ${home}: start the capture instance once first`);
    const dir = join(home, "shared", "cli", "claude", version);
    const pkg = join(dir, "node_modules", PACKAGE_DIR);
    const bin = join(dir, "node_modules", ".bin");
    mkdirSync(pkg, { recursive: true });
    mkdirSync(bin, { recursive: true });
    copyFileSync(join(here, "fake-claude", "cli.mjs"), join(pkg, "cli.mjs"));
    copyFileSync(script, join(pkg, "conversation.json"));
    // The stand-in reports the version it was installed as, so a pin bump needs no edit here.
    writeFileSync(join(pkg, ".version"), version);
    writeFileSync(join(bin, "claude.cmd"), windowsShim());
    writeFileSync(join(bin, "claude"), posixShim(), { mode: 0o755 });
    writeFileSync(join(dir, COMPLETE_MARKER), version);
    return dir;
}

/** Installs the stand-in where the running app looks, which is its own pin,
 *  not this checkout's. Says both versions when they differ. */
export function installCaptureClaude(home, script) {
    const checkout = pinnedClaudeVersion();
    const version = appClaudePin(home);
    if (version !== checkout) {
        console.log(`stand-in Claude ${version}: the running app pins it, and this checkout pins ${checkout}`);
    }
    return installFakeClaude(home, script, version);
}

function main() {
    const argv = process.argv.slice(2);
    const get = (flag) => {
        const i = argv.indexOf(flag);
        return i >= 0 ? argv[i + 1] : undefined;
    };
    const home = get("--home");
    if (!home) {
        console.error("usage: install-fake-claude.mjs --home <AGENTMUX_HOME_OVERRIDE dir> [--script <conversation.json>] [--version <pin>]");
        process.exit(2);
    }
    try {
        const version = get("--version") ?? appClaudePin(home);
        console.log(`fake Claude Code: ${installFakeClaude(home, get("--script"), version)}`);
    } catch (err) {
        console.error(err.message);
        process.exit(2);
    }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) main();
