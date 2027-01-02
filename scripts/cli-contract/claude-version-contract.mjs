#!/usr/bin/env node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The checks a Claude Code version passes before the Toolchain may offer it.
// The real CLI is run the way AgentMux runs it for an agent (the persistent
// launch arguments, stream-json both ways), against a stand-in Messages API
// (fake-anthropic.mjs): no model, no credential, a throwaway home and config
// folder. Signing in and refreshing a sign-in need a real account and are
// reported as not run, never as passed.
//
// Usage: node scripts/cli-contract/claude-version-contract.mjs --claude <path>
//          [--previous <path of an older version>] [--json <results file>]
// Exit code 0 when no check failed.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { startFakeAnthropic } from "./fake-anthropic.mjs";

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const STEP_MS = 90_000;

/** The `type`s of the lines AgentMux reads from the CLI. Anything else is output it would not understand. */
export const KNOWN_EVENTS = new Set([
    "system",
    "assistant",
    "user",
    "result",
    "stream_event",
    "rate_limit_event",
    "control_request",
    "control_response",
]);

/** Lines the shipped version already sends that AgentMux passes over. A new one is not assumed to be harmless. */
export const IGNORED_EVENTS = new Set(["tool_progress"]);

/** `persistent_launch_args`, or a single turn's `launch_args`, as srv's Claude provider definition has them. */
export function launchArgs(claudeRs, field = "persistent_launch_args") {
    const block = claudeRs.match(new RegExp(`\\b${field}: (?:Some\\()?&\\[([\\s\\S]*?)\\]`));
    if (!block) throw new Error(`${field} not found in the Claude provider`);
    return [...block[1].replace(/\/\/[^\n]*/g, "").matchAll(/"([^"]*)"/g)].map((m) => m[1]);
}

/**
 * What AgentMux adds to a launch beside the provider's own arguments: the model and effort, its settings, MCP file,
 * folders and the tool limit. `--allowedTools` takes a list, so it stays last.
 */
export function addedFlags({ settings, mcpConfig, folder }) {
    return [
        "--model", "claude-sonnet-5-5",
        "--effort", "medium",
        "--settings", settings,
        "--setting-sources", "user",
        "--mcp-config", mcpConfig,
        "--add-dir", folder,
        "--plugin-dir", folder,
        "--max-turns", "5",
        "--permission-mode", "dontAsk",
        "--tools", "Read,Grep,Glob,Bash",
        "--allowedTools", "Bash(git status)",
    ];
}

/** One CLI process, spoken to over stdin and read line by line from stdout. */
export class Session {
    constructor(claude, args, options) {
        this.events = [];
        this.stderr = "";
        this.waiting = [];
        this.exited = false;
        this.child = spawn(claude, args, { ...options, stdio: ["pipe", "pipe", "pipe"] });
        // A CLI that exits at once breaks the pipe: that is a failed check, reported when the process closes.
        this.child.stdin.on("error", () => {});
        let buffer = "";
        this.child.stdout.on("data", (data) => {
            buffer += data;
            const lines = buffer.split(/\r?\n/);
            buffer = lines.pop();
            for (const line of lines.filter(Boolean)) this.read(line);
        });
        this.child.stderr.on("data", (data) => (this.stderr = (this.stderr + data).slice(-4000)));
        this.closed = new Promise((resolve) => {
            const end = () => {
                this.exited = true;
                this.wake();
                resolve();
            };
            this.child.on("close", end);
            this.child.on("error", end);
        });
    }

    read(line) {
        let event;
        try {
            event = JSON.parse(line);
        } catch {
            event = { type: "not json", line };
        }
        this.events.push(event);
        // As AgentMux answers: a tool is allowed with the input it asked for.
        if (event.type === "control_request" && event.request?.subtype === "can_use_tool") {
            this.send({
                type: "control_response",
                response: { subtype: "success", request_id: event.request_id, response: { behavior: "allow", updatedInput: event.request.input ?? {} } },
            });
        }
        this.wake();
    }

    wake() {
        for (const check of [...this.waiting]) check();
    }

    send(message) {
        if (!this.exited) this.child.stdin.write(JSON.stringify(message) + "\n");
    }

    say(text) {
        this.send({ type: "user", message: { role: "user", content: text } });
    }

    interrupt() {
        this.send({ type: "control_request", request_id: `contract-${Date.now()}`, request: { subtype: "interrupt" } });
    }

    /** The first event from index `from` on that `wanted` accepts. */
    next(wanted, from, what) {
        return new Promise((resolve, reject) => {
            const done = (settle, value) => {
                clearTimeout(timer);
                this.waiting.splice(this.waiting.indexOf(check), 1);
                settle(value);
            };
            const check = () => {
                const found = this.events.slice(from).find(wanted);
                if (found) done(resolve, found);
                else if (this.exited) done(reject, new Error(`the CLI exited before ${what}: ${this.stderr.slice(-600)}`));
            };
            const timer = setTimeout(() => done(reject, new Error(`no ${what} within ${STEP_MS / 1000}s`)), STEP_MS);
            this.waiting.push(check);
            check();
        });
    }

    /** Sends `text` and returns that turn's `result`. */
    async turn(text) {
        const from = this.events.length;
        this.say(text);
        return this.next((e) => e.type === "result", from, `a result for ${JSON.stringify(text)}`);
    }

    async close() {
        if (!this.exited) this.child.stdin.end();
        const killer = setTimeout(() => this.child.kill(), 10_000);
        await this.closed;
        clearTimeout(killer);
    }
}

function succeeded(result, what) {
    if (result.subtype !== "success" || result.is_error) throw new Error(`${what}: ${result.subtype} ${String(result.result ?? "").slice(0, 300)}`);
}

async function until(holds, what) {
    const end = Date.now() + STEP_MS;
    while (!holds()) {
        if (Date.now() > end) throw new Error(`no ${what} within ${STEP_MS / 1000}s`);
        await new Promise((r) => setTimeout(r, 100));
    }
}

/** Stops a turn while its tool runs. A result sent before the stop would pass a CLI that ignores it. */
export async function stopARunningTurn(session, from, running) {
    await until(running, "the slow command running");
    await new Promise((r) => setTimeout(r, 1000));
    if (session.events.slice(from).some((e) => e.type === "result")) throw new Error("the turn ended before it could be stopped");
    const at = session.events.length;
    const before = Date.now();
    session.interrupt();
    await session.next((e) => e.type === "result", at, "a result after the interrupt");
    if (Date.now() - before > 30_000) throw new Error("the interrupt took over 30s");
}

const versionOf = (claude, env) => spawnSync(claude, ["--version"], { env, encoding: "utf8", timeout: STEP_MS }).stdout?.match(/\d+\.\d+\.\d+/)?.[0];

export async function run({ claude, previous }) {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "claude-contract-"));
    const [work, config, home] = ["work", "config", "home"].map((name) => path.join(dir, name));
    for (const d of [work, config, home]) fs.mkdirSync(d);
    const calls = [];
    let inputTokens = 1;
    const api = await startFakeAnthropic(calls, { inputTokens: () => inputTokens });
    const env = {};
    for (const key of ["PATH", "Path", "SystemRoot", "SYSTEMROOT", "TEMP", "TMP", "ComSpec", "PATHEXT", "CLAUDE_CODE_GIT_BASH_PATH"]) {
        if (process.env[key] !== undefined) env[key] = process.env[key];
    }
    Object.assign(env, {
        HOME: home,
        USERPROFILE: home,
        APPDATA: home,
        LOCALAPPDATA: home,
        ANTHROPIC_BASE_URL: api.url,
        ANTHROPIC_API_KEY: "contract-test-not-a-key",
        CLAUDE_CONFIG_DIR: config,
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
        DISABLE_AUTOUPDATER: "1",
    });
    const claudeRs = fs.readFileSync(path.join(ROOT, "crates/srv-core/src/backend/providers/claude.rs"), "utf8");
    const args = launchArgs(claudeRs);
    const added = { settings: path.join(dir, "settings.json"), mcpConfig: path.join(dir, "mcp.json"), folder: path.join(dir, "added") };
    fs.writeFileSync(added.settings, "{}");
    fs.writeFileSync(added.mcpConfig, '{"mcpServers":{}}');
    fs.mkdirSync(added.folder);
    const sessions = [];
    // No MCP server from this computer: the CLI would otherwise pick up any configured in a folder above the temp one.
    const open = (bin, resume) => {
        const own = [...args, "--strict-mcp-config"];
        const session = new Session(bin, resume ? [...own, "--resume", resume] : own, { cwd: work, env });
        sessions.push(session);
        return session;
    };
    const idOf = (session) => session.events.findLast((e) => e.session_id)?.session_id;
    /** Whether the API was sent `text` in a request after the first `from`. */
    const sent = (text, from = 0) => api.requests.slice(from).some((r) => JSON.stringify(r.body ?? {}).includes(text));

    const checks = {};
    const notes = {};
    const check = async (name, body, needs = true) => {
        if (!needs) {
            checks[name] = "not_run";
            return;
        }
        try {
            await body();
            checks[name] = "pass";
        } catch (error) {
            checks[name] = "fail";
            notes[name] = String(error.message ?? error);
        }
    };

    const version = versionOf(claude, env);
    const older = previous ? versionOf(previous, env) : undefined;
    await check("answers_version", async () => {
        if (!version) throw new Error("no version number in --version");
    });

    let session;
    let id;
    await check("flags_and_a_turn", async () => {
        session = open(claude);
        succeeded(await session.turn("contract-first"), "the turn");
        id = idOf(session);
        if (!id) throw new Error("no session id in the output");
    });
    await check(
        "a_tool_call",
        async () => {
            const from = session.events.length;
            calls.push({ command: "echo contract-tool-output > tool.txt && cat tool.txt", description: "contract" });
            succeeded(await session.turn("contract-tool"), "the turn");
            const seen = session.events.slice(from);
            if (!seen.some((e) => e.type === "control_request" && e.request?.subtype === "can_use_tool")) throw new Error("no permission request on stdout");
            if (!seen.some((e) => e.type === "user" && JSON.stringify(e.message).includes("contract-tool-output"))) throw new Error("no tool result with the output");
        },
        Boolean(id),
    );
    await check(
        "a_message_in_the_middle_of_a_turn",
        async () => {
            const from = session.events.length;
            const requests = api.requests.length;
            calls.push({ command: "echo . > slow.txt && sleep 4", description: "contract" });
            session.say("contract-slow");
            await session.next((e) => e.type === "control_request", from, "the tool to start");
            session.say("contract-midturn");
            await until(() => sent("contract-midturn", requests), "request carrying the second message");
            await session.next((e) => e.type === "result", from, "a result");
        },
        Boolean(id),
    );
    await check(
        "stop_then_a_new_turn",
        async () => {
            const from = session.events.length;
            calls.push({ command: "echo . > stop.txt && sleep 60", description: "contract" });
            session.say("contract-to-stop");
            await session.next((e) => e.type === "control_request" && e.request?.subtype === "can_use_tool", from, "the tool to start");
            await stopARunningTurn(session, from, () => fs.existsSync(path.join(work, "stop.txt")));
            succeeded(await session.turn("contract-after-stop"), "the turn after stopping");
        },
        Boolean(id),
    );
    await session?.close();

    await check("the_flags_agentmux_adds", async () => {
        const full = new Session(claude, [...args, "--strict-mcp-config", ...addedFlags(added)], { cwd: work, env });
        sessions.push(full);
        succeeded(await full.turn("contract-added-flags"), "the turn");
        await full.close();
    });
    await check("the_arguments_of_a_single_turn", async () => {
        const one = new Session(claude, [...launchArgs(claudeRs, "launch_args"), "--strict-mcp-config"], { cwd: work, env });
        sessions.push(one);
        one.child.stdin.end("contract-single-turn");
        succeeded(await one.next((e) => e.type === "result", 0, "a result"), "the turn");
        await one.close();
    });

    await check(
        "resume",
        async () => {
            const requests = api.requests.length;
            session = open(claude, id);
            succeeded(await session.turn("contract-resumed"), "the resumed turn");
            if (!sent("contract-first", requests)) throw new Error("the earlier conversation was not sent again");
        },
        Boolean(id),
    );
    await check(
        "compaction_asked_for",
        async () => {
            const from = session.events.length;
            session.say("/compact");
            await session.next((e) => e.type === "system" && e.subtype === "compact_boundary", from, "a compaction boundary");
            await session.next((e) => e.type === "result", from, "a result");
            succeeded(await session.turn("contract-after-compact"), "the turn after compaction");
        },
        checks.resume === "pass",
    );
    await check(
        "compaction_automatic",
        async () => {
            const from = session.events.length;
            inputTokens = 990_000;
            succeeded(await session.turn("contract-fill"), "the filling turn");
            inputTokens = 1;
            succeeded(await session.turn("contract-over"), "the turn after it");
            if (!session.events.slice(from).some((e) => e.type === "system" && e.subtype === "compact_boundary")) throw new Error("a nearly full context was not compacted");
        },
        checks.resume === "pass",
    );
    await session?.close();

    // A session made by `first`, resumed by `then`, on one config folder.
    const across = async (first, then, tag) => {
        const made = open(first);
        succeeded(await made.turn(`contract-${tag}-made`), `the turn on the first version`);
        const made_id = idOf(made);
        await made.close();
        const requests = api.requests.length;
        const resumed = open(then, made_id);
        succeeded(await resumed.turn(`contract-${tag}-resumed`), `the turn on the second version`);
        const kept = sent(`contract-${tag}-made`, requests);
        await resumed.close();
        if (!kept) throw new Error("the earlier conversation was not sent again");
    };
    await check("resume_from_the_previous_version", () => across(previous, claude, "forward"), Boolean(previous));
    await check("resume_back_on_the_previous_version", () => across(claude, previous, "back"), Boolean(previous));
    await check(
        "previous_version_on_a_folder_this_one_wrote",
        async () => {
            const old = open(previous);
            succeeded(await old.turn("contract-shared-folder"), "the older version's turn");
            await old.close();
        },
        Boolean(previous),
    );
    await check("sign_in_and_refresh", null, false);

    await Promise.all(sessions.map((s) => s.close()));
    await check("output_is_all_understood", async () => {
        const unknown = new Set(sessions.flatMap((s) => s.events.map((e) => e.type)).filter((type) => !KNOWN_EVENTS.has(type) && !IGNORED_EVENTS.has(type)));
        if (unknown.size) throw new Error(`lines of unknown type: ${[...unknown].join(", ")}`);
    });
    await api.close();
    try {
        fs.rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
    } catch {
        // A temp directory left behind doesn't change the result.
    }
    return { provider: "claude", version, previous: older, platform: `${process.platform}-${process.arch}`, checks, notes };
}

async function main(argv) {
    const value = (flag) => (argv.includes(flag) ? argv[argv.indexOf(flag) + 1] : undefined);
    const claude = value("--claude");
    if (!claude) {
        console.error("usage: claude-version-contract.mjs --claude <path> [--previous <path>] [--json <file>]");
        process.exit(2);
    }
    const results = await run({ claude, previous: value("--previous") });
    console.log(`Claude Code ${results.version} (previous: ${results.previous ?? "none"}) on ${results.platform}`);
    for (const [name, outcome] of Object.entries(results.checks)) {
        console.log(`${outcome.padEnd(7)} ${name}${results.notes[name] ? `: ${results.notes[name]}` : ""}`);
    }
    if (value("--json")) fs.writeFileSync(value("--json"), JSON.stringify(results, null, 2) + "\n");
    process.exit(Object.values(results.checks).includes("fail") ? 1 : 0);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) await main(process.argv.slice(2));
