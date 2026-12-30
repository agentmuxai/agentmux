// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The scripted stand-in for Claude Code (fake-claude/cli.mjs) and its
// installer. The stand-in runs as a real process here, as srv runs it.

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { PICKER_AGENTS, SHOT_AGENT, setup, shots as agentShots } from "./agent-shots.mjs";
import { appClaudePin, claudePinInImage, claudePinOfSource, COMPLETE_MARKER, discoveryHostPids, homeProblem, installFakeClaude, pinnedClaudeVersion, posixShim, srvExeForHost, windowsShim } from "./install-fake-claude.mjs";
import conversation from "./fake-claude/conversation.json" with { type: "json" };

const CLI = join(__dirname, "fake-claude", "cli.mjs");

/** Runs the stand-in with `script`, sends `messages` one per line, and
 *  resolves with every line it wrote once `results` turns have ended. */
function run(script, messages, results = messages.length) {
    const dir = mkdtempSync(join(tmpdir(), "fake-claude-"));
    const path = join(dir, "conversation.json");
    writeFileSync(path, JSON.stringify({ msPerChunk: 0, ...script }));
    return new Promise((resolve, reject) => {
        const child = spawn(process.execPath, [CLI, "--input-format", "stream-json", "--output-format", "stream-json"], {
            env: { ...process.env, FAKE_CLAUDE_SCRIPT: path },
        });
        const lines = [];
        let buf = "";
        let done = 0;
        const timer = setTimeout(() => {
            child.kill();
            reject(new Error(`timed out; got ${lines.length} lines`));
        }, 10000);
        child.stdout.on("data", (d) => {
            buf += d;
            let i;
            while ((i = buf.indexOf("\n")) >= 0) {
                const obj = JSON.parse(buf.slice(0, i));
                buf = buf.slice(i + 1);
                lines.push(obj);
                if (obj.type === "result" && ++done === results) {
                    clearTimeout(timer);
                    child.stdin.end();
                    resolve(lines);
                }
            }
        });
        for (const m of messages) child.stdin.write(JSON.stringify({ type: "user", message: { role: "user", content: m } }) + "\n");
    });
}

describe("fake Claude Code", () => {
    it("reports the pinned version and a signed-in demo account", () => {
        const v = spawnSync(process.execPath, [CLI, "--version"], { encoding: "utf8" });
        expect(v.stdout.trim()).toBe(`${pinnedClaudeVersion()} (Claude Code)`);
        const a = spawnSync(process.execPath, [CLI, "auth", "status", "--json"], { encoding: "utf8" });
        expect(JSON.parse(a.stdout)).toMatchObject({ loggedIn: true, emailAddress: "dev@acme.example" });
    });

    it("plays the matching turn: init, streamed text, a tool call and its result, then the result line", async () => {
        const lines = await run(
            {
                turns: [
                    { match: "other", steps: [{ text: "not this one" }] },
                    {
                        match: "badge",
                        steps: [
                            { text: "Reading it." },
                            { tool: "Read", input: { file_path: "a.ts" }, result: "1\tx", runMs: 0, extra: { file: { startLine: 1, numLines: 1 } } },
                        ],
                        usage: { input_tokens: 5, output_tokens: 7 },
                    },
                ],
            },
            ["fix the badge"]
        );
        expect(lines[0]).toMatchObject({ type: "system", subtype: "init" });
        const text = lines
            .filter((l) => l.event?.delta?.type === "text_delta")
            .map((l) => l.event.delta.text)
            .join("");
        expect(text).toBe("Reading it.");
        const toolUse = lines.find((l) => l.type === "assistant" && l.message.content[0].type === "tool_use");
        expect(toolUse.message.content[0]).toMatchObject({ name: "Read", input: { file_path: "a.ts" } });
        const result = lines.find((l) => l.type === "user");
        expect(result.message.content[0]).toMatchObject({ type: "tool_result", tool_use_id: toolUse.message.content[0].id, content: "1\tx" });
        expect(result.tool_use_result).toEqual({ file: { startLine: 1, numLines: 1 } });
        expect(lines.at(-1)).toMatchObject({ type: "result", subtype: "success", usage: { input_tokens: 5, output_tokens: 7 } });
    });

    it("answers AgentMux's context message with an empty turn, without using up a scripted one", async () => {
        const lines = await run({ turns: [{ steps: [{ text: "hello" }] }] }, ["# Session Context\n...", "hi"]);
        const results = lines.filter((l) => l.type === "result");
        expect(results).toHaveLength(2);
        const firstTurn = lines.slice(0, lines.indexOf(results[0]));
        expect(firstTurn.some((l) => l.type === "assistant")).toBe(false);
        expect(lines.some((l) => l.event?.delta?.text === "hello")).toBe(true);
    });

    it("runs out of quota on a limit step: a rejected rate_limit_event with resetsAt, then an error result, on every turn until the reset", async () => {
        const before = Date.now();
        const lines = await run(
            { turns: [{ steps: [{ text: "working" }] }, { steps: [{ limit: { inMs: 120000, window: "seven_day" } }] }, { steps: [{ text: "never" }] }] },
            ["one", "two", "three"]
        );
        const results = lines.filter((l) => l.type === "result");
        expect(results.map((r) => r.is_error)).toEqual([false, true, true]);
        expect(results[1].result).toMatch(/^You've hit your weekly limit · resets [A-Z][a-z]{2} \d{1,2}, \d{1,2}(:\d{2})?(am|pm) \(.+\)$/);
        const events = lines.filter((l) => l.type === "rate_limit_event");
        expect(events).toHaveLength(2);
        const info = events[0].rate_limit_info;
        expect(info).toMatchObject({ status: "rejected", rateLimitType: "seven_day" });
        expect(info.resetsAt * 1000).toBeGreaterThanOrEqual(Math.floor(before / 1000) * 1000 + 119000);
        expect(info.resetsAt * 1000).toBeLessThanOrEqual(Date.now() + 121000);
        expect(lines.some((l) => l.event?.delta?.text === "never")).toBe(false);
    });
});

describe("install-fake-claude", () => {
    it("reads a release srv's Claude pin from beside the package name", () => {
        expect(claudePinInImage(Buffer.from("xx@anthropic-ai/claude-code2.1.321yy"))).toBe("2.1.321");
        expect(claudePinInImage(Buffer.from("@anthropic-ai/claude-code\u00002.1.288"))).toBe("2.1.288");
        expect(claudePinInImage(Buffer.from("no package here"))).toBeNull();
        // The mark wins over whatever happens to sit beside the package name.
        expect(claudePinInImage(Buffer.from("@anthropic-ai/claude-code9.9.9..agentmux-claude-pin=2.1.354;x"))).toBe("2.1.354");
    });

    it("takes the srv that shares the capture host's launcher", () => {
        const processes = [
            { pid: 1, ppid: 0, exe: "C:/AgentMux/agentmux.exe" },
            { pid: 2, ppid: 1, exe: "C:/AgentMux/agentmux-host.exe" },
            { pid: 3, ppid: 1, exe: "C:/AgentMux/agentmux-srv-0.60.63.exe" },
            { pid: 8, ppid: 7, exe: "C:/Other/agentmux.exe" },
            { pid: 9, ppid: 8, exe: "C:/Other/agentmux-srv.exe" },
        ];
        expect(srvExeForHost(processes, 2)).toBe("C:/AgentMux/agentmux-srv-0.60.63.exe");
        expect(srvExeForHost(processes, 99)).toBeNull();
    });

    it("finds the live host pid and ignores a cache copy", () => {
        const home = mkdtempSync(join(tmpdir(), "fake-claude-discover-"));
        const data = join(home, "channels", "stable", "versions", "0.60.63", "data");
        mkdirSync(data, { recursive: true });
        writeFileSync(join(data, "instance.json"), JSON.stringify({ host_pid: 42, web_endpoint: "http://127.0.0.1:1" }));
        mkdirSync(join(home, "cef-cache", "Default"), { recursive: true });
        writeFileSync(join(home, "cef-cache", "Default", "instance.json"), JSON.stringify({ host_pid: 99 }));
        expect(discoveryHostPids(home)).toEqual([42]);
    });

    it("installs at the running app's pin, and names this checkout's when that pin cannot be read", () => {
        const image = Buffer.from("@anthropic-ai/claude-code2.1.321");
        const processes = [
            { pid: 1, ppid: 0, exe: "C:/AgentMux/agentmux.exe" },
            { pid: 2, ppid: 1, exe: "C:/AgentMux/agentmux-host.exe" },
            { pid: 3, ppid: 1, exe: "C:/AgentMux/agentmux-srv.exe" },
        ];
        const deps = {
            listProcesses: () => processes,
            hostPids: () => [2],
            readImage: (exe) => {
                expect(exe).toContain("agentmux-srv.exe");
                return image;
            },
            checkoutPin: "2.1.354",
        };
        expect(appClaudePin("/capture", deps)).toBe("2.1.321");
        expect(() => appClaudePin("/capture", { ...deps, hostPids: () => [], checkoutPin: pinnedClaudeVersion() })).toThrow(
            new RegExp(`no running capture instance[\\s\\S]*${pinnedClaudeVersion().replace(/\./g, "\\.")}[\\s\\S]*release's own tag`)
        );
    });

    it("reads Claude's pinned version from the toolchain baseline", () => {
        expect(pinnedClaudeVersion('{"providers":{"claude":{"version":"2.1.288"}}}')).toBe("2.1.288");
        expect(() => pinnedClaudeVersion('{"providers":{}}')).toThrow(/baseline/);
        expect(pinnedClaudeVersion()).toMatch(/^\d+\.\d+\.\d+/);
    });

    it("reads an older revision's pin from the provider table", () => {
        const table = 'npm_package: "@other/cli",\n pinned_version: "9.9.9",\n npm_package: "@anthropic-ai/claude-code",\n // note\n pinned_version: "2.1.288",';
        const older = (path) => {
            if (path.endsWith("baseline.json")) throw new Error("404");
            return table;
        };
        expect(claudePinOfSource(older)).toBe("2.1.288");
        expect(claudePinOfSource(() => '{"providers":{"claude":{"version":"2.1.354"}}}')).toBe("2.1.354");
        expect(() => claudePinOfSource((path) => older(path) && "nothing here")).toThrow(/pinned_version/);
    });

    it("installs under the version it is given: a build made before a pin moved looks for the old one", () => {
        const home = mkdtempSync(join(tmpdir(), "fake-claude-home-"));
        mkdirSync(join(home, "shared"));
        const dir = installFakeClaude(home, undefined, "2.1.288");
        expect(dir.replace(/\\/g, "/")).toMatch(/shared\/cli\/claude\/2\.1\.288$/);
        expect(existsSync(join(dir, COMPLETE_MARKER))).toBe(true);
        // without a version it is this checkout's pin
        expect(installFakeClaude(home).replace(/\\/g, "/")).toContain(`/claude/${pinnedClaudeVersion()}`);
    });

    it("writes a shim in the shape srv's .cmd parser accepts", () => {
        // crates/common/src/cli.rs: a line with %dp0%\ and %* naming a .mjs.
        const line = windowsShim()
            .split("\r\n")
            .find((l) => l.includes("%dp0%\\") && l.includes("%*"));
        expect(line).toMatch(/"%dp0%\\\.\.\\agentmux-fake-claude\\cli\.mjs" %\*$/);
        expect(posixShim()).toMatch(/^#!\/bin\/sh\nexec node .*cli\.mjs" "\$@"/);
    });

    it("refuses the machine's own data folder", () => {
        expect(homeProblem("/home/alice/.agentmux", "/home/alice/.agentmux")).toMatch(/own/);
        expect(homeProblem("/home/alice/.agentmux/", "/home/alice/.agentmux")).toMatch(/own/);
        expect(homeProblem("/tmp/capture-home", "/home/alice/.agentmux")).toBeNull();
    });

    it("refuses an alias of the machine's own data folder (a symlink or junction)", () => {
        const dir = mkdtempSync(join(tmpdir(), "fake-claude-home-"));
        const realHome = join(dir, ".agentmux");
        mkdirSync(realHome);
        const alias = join(dir, "capture-home");
        // A junction needs no privileges on Windows; elsewhere it's a symlink.
        symlinkSync(realHome, alias, "junction");
        expect(homeProblem(alias, realHome)).toMatch(/own/);
        expect(homeProblem(join(dir, "other"), realHome)).toBeNull();
    });

    describe("when the native realpath can't resolve a path (UNKNOWN on a junction)", () => {
        const unknown = () => {
            throw Object.assign(new Error("UNKNOWN: unknown error, realpath"), { code: "UNKNOWN" });
        };
        const missing = () => {
            throw Object.assign(new Error("ENOENT"), { code: "ENOENT" });
        };
        const table = (map) => (p) => map[p] ?? missing();

        it("falls back to the next resolver, so the alias is still refused", () => {
            const native = (p) => (p === "/a/alias" ? unknown() : table({ "/h/.agentmux": "/h/.agentmux" })(p));
            const next = table({ "/a/alias": "/h/.agentmux", "/h/.agentmux": "/h/.agentmux" });
            expect(homeProblem("/a/alias", "/h/.agentmux", [native, next])).toMatch(/own/);
            expect(homeProblem("/a/other", "/h/.agentmux", [native, next])).toBeNull();
        });

        it("refuses a path no resolver can resolve, rather than comparing it as written", () => {
            const next = table({ "/h/.agentmux": "/h/.agentmux" });
            expect(homeProblem("/a/alias", "/h/.agentmux", [unknown, unknown])).toMatch(/can't be told apart/);
            expect(homeProblem("/h/.agentmux", "/a/alias", [next, unknown])).toMatch(/can't be told apart/);
        });

        it("compares a path that does not exist yet as written", () => {
            expect(homeProblem("/new/home", "/h/.agentmux", [missing, missing])).toBeNull();
            expect(homeProblem("/h/.agentmux", "/h/.agentmux", [missing, missing])).toMatch(/own/);
        });
    });
});

describe("agent suite", () => {
    it("has unique ids, a verify and a cleanup on every shot, and a setup", () => {
        const ids = agentShots.map((s) => s.id);
        expect(new Set(ids).size).toBe(ids.length);
        for (const s of agentShots) {
            expect(s.verify, s.id).toBeTruthy();
            expect(typeof s.cleanup, s.id).toBe("function");
        }
        expect(typeof setup).toBe("function");
        expect(PICKER_AGENTS).not.toContain(SHOT_AGENT);
    });

    it("scripts turns whose matches don't overlap", () => {
        // A message plays the first unplayed turn whose match it contains, so
        // no match may contain another.
        const matches = conversation.turns.map((t) => t.match?.toLowerCase()).filter(Boolean);
        for (const a of matches) for (const b of matches) if (a !== b) expect(a.includes(b), `${a} / ${b}`).toBe(false);
    });
});
