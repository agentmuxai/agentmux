// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { fakeAdapter, fakeDriver } from "./fakes.mjs";
import { runCliLaunch } from "./runner.mjs";
import { assertRun } from "./schema.mjs";
import { createTerminal } from "./terminal.mjs";

const product = { id: "democli", client: "cli", kind: "cli" };
const mock = { url: "http://127.0.0.1:1", first: "Framewindow", last: "backendflush." };
let dirs = [];
afterEach(() => {
    for (const d of dirs) rmSync(d, { recursive: true, force: true });
    dirs = [];
});

/**
 * A driver whose `spawnPty` makes a terminal that the command "writes" to at fixed offsets from the launch: `script` is
 * [[offsetMs, text]] before the prompt is typed, `reply` is [[offsetMs after typing, text]].
 */
function cliSetup({ script = [[120, "Claude Code v1\n"], [300, "> ready (shift+tab)"]], reply = [[900, "Frame window process"], [1100, " backend flush."]], over = {} } = {}) {
    const driver = fakeDriver({ os: "linux", metric: "pss" });
    const typed = [];
    let term;
    driver.spawnPty = async () => {
        const t0 = driver.state.t;
        driver.state.procs.push({ pid: 100, ppid: 1, name: "democli", exe: "/opt/democli/bin", startedAt: t0 });
        const queue = script.map(([dt, text]) => ({ at: t0 + dt, text }));
        const flush = () => {
            for (const item of queue.filter((q) => q.at <= driver.state.t).sort((x, y) => x.at - y.at)) {
                queue.splice(queue.indexOf(item), 1);
                term.feed({ event: "output", t: item.at, data: item.text });
            }
        };
        // the command "writes" on the fake clock: time passes only when the terminal sleeps
        term = createTerminal({ now: driver.now, sleep: async (ms) => { driver.state.t += ms; flush(); }, send: (m) => typed.push(m) });
        term.feed({ event: "started", t: t0, pid: 100 });
        const write = term.write;
        term.write = (text) => {
            write(text);
            queue.push(...reply.map(([dt, t]) => ({ at: driver.state.t + dt, text: t })));
        };
        return { pid: 100, startedAt: t0, terminal: term };
    };
    Object.assign(driver, over);
    const adapter = fakeAdapter(driver, {
        describe: () => ({ id: "democli", kind: "cli" }),
        launch: async (ctx) => driver.spawnPty({}),
        processTree: () => ({ roots: [100], installPath: "/opt/democli" }),
        terminal: () => ({ promptReady: /ClaudeCodev1[\s\S]*ready\(shift/, prompt: "say hi\r" }),
        stop: async () => {
            await driver.terminate([100]);
        },
        ...over.adapter,
    });
    return { driver, adapter, typed, term: () => term };
}

const run = (driver, adapter, extra = {}) => runCliLaunch({ driver, adapter, product, harness: { commit: "abc", configHash: "def" }, profile: "monthly", seq: 1, ctx: {}, mock, kind: "warm", timeoutMs: 5000, ...extra });

describe("runCliLaunch", () => {
    it("measures the first output, the prompt ready, the first streamed token and the end of the reply, from the launch", async () => {
        const { driver, adapter, typed } = cliSetup();
        const { run: r } = await run(driver, adapter);
        expect(r.markers).toEqual({ t1Ms: 120, t2Ms: 300, t3Ms: expect.any(Number), t4Ms: expect.any(Number) });
        expect(r.markers.t3Ms).toBe(300 + 900);
        expect(r.markers.t4Ms).toBe(300 + 1100);
        expect(typed).toEqual([{ write: "say hi\r" }]);
        expect(r.valid).toBe(true);
        expect(r.product.kind).toBe("cli");
        expect(() => assertRun(r)).not.toThrow();
        expect(adapter.calls).toEqual(["settings"]);
        expect(driver.state.terminated).toContain(100);
    });
    it("is invalid, with the marker named, when the prompt never shows; nothing is typed and the product is still ended", async () => {
        const { driver, adapter, typed } = cliSetup({ script: [[100, "starting..."]] });
        const { run: r } = await run(driver, adapter, { timeoutMs: 1000 });
        expect(r.markers).toMatchObject({ t1Ms: 100, t2Ms: null, t3Ms: null, t4Ms: null });
        expect(r.valid).toBe(false);
        expect(r.invalidReasons.join(" ")).toMatch(/marker t2Ms was not reached/);
        expect(typed).toEqual([]);
        expect(driver.state.terminated).toContain(100);
    });
    it("sends the submit key a moment after the text, when the adapter asks for it", async () => {
        const { driver, adapter, typed } = cliSetup({ over: { adapter: { terminal: () => ({ promptReady: /ClaudeCodev1[\s\S]*ready\(shift/, prompt: "say hi", submit: "\r", submitAfterMs: 400 }) } } });
        const { run: r } = await run(driver, adapter);
        expect(typed).toEqual([{ write: "say hi" }, { write: "\r" }]);
        expect(r.valid).toBe(true);
    });
    it("has no end of the reply when only its first words came", async () => {
        const { driver, adapter } = cliSetup({ reply: [[500, "Frame window"]] });
        const { run: r } = await run(driver, adapter, { timeoutMs: 1000 });
        expect(r.markers.t3Ms).toBe(800);
        expect(r.markers.t4Ms).toBeNull();
        expect(r.valid).toBe(false);
    });
    it("is skipped when the host is not quiet, and refuses a driver with no terminal or a run with no mock", async () => {
        const quiet = cliSetup();
        quiet.driver.state.quietOk = false;
        expect(await run(quiet.driver, quiet.adapter)).toEqual({ skipped: "busy" });
        const none = cliSetup();
        delete none.driver.spawnPty;
        await expect(run(none.driver, none.adapter)).rejects.toThrow(/cannot run a command-line product in a terminal/);
        await expect(run(quiet.driver, quiet.adapter, { mock: undefined })).rejects.toThrow(/needs the mock model/);
    });
    it("saves what was on the terminal at each marker beside the run's evidence", async () => {
        const root = mkdtempSync(join(tmpdir(), "bench-cli-"));
        dirs.push(root);
        const { driver, adapter } = cliSetup();
        const { run: r } = await run(driver, adapter, { ctx: { evidenceRoot: root } });
        const files = readdirSync(join(root, r.runId));
        expect(files.map((f) => f.replace(/-\d+\.txt$/, "")).sort()).toEqual(["first-token", "prompt", "reply-end"]);
        expect(readFileSync(join(root, r.runId, files.find((f) => f.startsWith("reply-end"))), "utf8")).toMatch(/backend flush\./);
    });
    it("empties the cache for a cold launch only", async () => {
        const a = cliSetup();
        await run(a.driver, a.adapter, { kind: "cold" });
        const b = cliSetup();
        await run(b.driver, b.adapter, { kind: "warm" });
        expect(a.driver.state.coldCalls).toBe(1);
        expect(b.driver.state.coldCalls).toBe(0);
    });
});
