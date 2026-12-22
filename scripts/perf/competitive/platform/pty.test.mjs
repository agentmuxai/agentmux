// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { spawnSync } from "node:child_process";
import { describe, expect, it } from "vitest";
import { spawnTerminal } from "./pty.mjs";

const clock = () => {
    const s = { t: 1000 };
    return { s, now: () => s.t, sleep: async (ms) => (s.t += ms) };
};

describe("spawnTerminal", () => {
    it("gives the command's pid and fork time once it has started, and a terminal fed with what it writes and how it ends", async () => {
        const { now, sleep } = clock();
        let given;
        const start = (file, args, options) => {
            given = { file, args, options };
            let listener;
            return { onLine: (fn) => ((listener = fn), queueMicrotask(() => [{ event: "started", t: 1234, pid: 42 }, { event: "output", t: 1250, data: "hi" }, { event: "exit", t: 1300, code: 0 }].forEach((e) => listener(JSON.stringify(e))))), write: () => {}, stop: () => {} };
        };
        const r = await spawnTerminal({ exe: "/bin/x", args: ["a"], cwd: "/w", env: { A: "1" }, now, sleep, start });
        expect(r).toMatchObject({ pid: 42, startedAt: 1234 });
        expect(r.terminal.firstOutputAt).toBe(1250);
        expect(r.terminal.exited.code).toBe(0);
        expect(given.file).toBe("python3");
        expect(given.args.slice(-3)).toEqual(["--", "/bin/x", "a"]);
        expect(given.args).toContain("--cwd");
        expect(given.options).toMatchObject({ stdin: true, env: { A: "1" } });
    });
    it("says why the command did not start", async () => {
        const { now, sleep } = clock();
        const start = () => ({ onLine: (fn) => queueMicrotask(() => fn(JSON.stringify({ event: "exit", t: 1, code: 2, error: "no command" }))), write() {}, stop() {} });
        await expect(spawnTerminal({ exe: "x", now, sleep, start })).rejects.toThrow(/did not start: no command/);
        const silent = () => ({ onLine() {}, write() {}, stop() {} });
        await expect(spawnTerminal({ exe: "x", now, sleep, start: silent, timeoutMs: 100 })).rejects.toThrow(/did not start within/);
    });
});

describe("the pseudo-terminal helper, for real", () => {
    const ok = process.platform !== "win32" && spawnSync("python3", ["--version"]).status === 0;
    it.runIf(ok)("runs a shell in a terminal, types into it, and sees it exit", async () => {
        const s = { t: Date.now() };
        const r = await spawnTerminal({ exe: "sh", args: ["-c", "read line; echo got:$line; exit 3"], env: { PATH: process.env.PATH, TERM: "xterm" }, now: () => Date.now(), sleep: (ms) => new Promise((x) => setTimeout(x, ms)) });
        expect(r.pid).toBeGreaterThan(0);
        expect(Math.abs(r.startedAt - s.t)).toBeLessThan(5000);
        r.terminal.write("hello\r");
        expect(await r.terminal.waitFor("got:hello", { timeoutMs: 5000 })).toBeGreaterThan(0);
        for (let i = 0; i < 100 && r.terminal.exited?.code == null; i++) await new Promise((x) => setTimeout(x, 20));
        expect(r.terminal.exited.code).toBe(3);
        r.terminal.close();
    });
});
