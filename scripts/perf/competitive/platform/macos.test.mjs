// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { assertDriver } from "./driver.mjs";
import { buildHelper, createMacosDriver, loadFromTop } from "./macos.mjs";
import { createDriver, SUPPORTED } from "./index.mjs";

const HELPER = "/h/probe";

/** A clock that moves when something sleeps, and an exec that answers from `answer({ file, args })`. */
function setup(answer, over = {}) {
    const state = { t: 1000, calls: [] };
    const exec = async (file, args, options) => {
        state.calls.push({ file, args, options });
        return answer({ file, args });
    };
    const driver = createMacosDriver({ exec, now: () => state.t, sleep: async (ms) => (state.t += ms), ensureHelper: async () => HELPER, ...over });
    return { driver, state };
}

function fakeHelper({ ready = true, readyEvent = null, exitError = null } = {}) {
    const h = { writes: [], stopped: false, listener: null, hooks: [], given: null };
    h.emit = (e) => h.listener?.(JSON.stringify(e));
    h.onWrite = (fn) => h.hooks.push(fn);
    h.options = {
        startHelper: (o) => {
            h.given = o;
            return {
                onLine: (fn) => {
                    h.listener = fn;
                    if (ready) queueMicrotask(() => h.emit(readyEvent ?? { event: "ready", t: 1 }));
                    if (exitError) queueMicrotask(() => h.emit({ event: "exit", t: null, error: exitError }));
                },
                stop: () => (h.stopped = true),
            };
        },
        writePids: (file, list) => {
            h.writes.push(list);
            h.hooks.forEach((fn) => fn(h.writes.length));
        },
    };
    return h;
}

const procs = (list) => JSON.stringify(list.map(([pid, ppid, name, startedAt]) => ({ pid, ppid, name, exe: `/Applications/${name}`, startedAt })));

describe("the macOS driver", () => {
    it("has every method of the driver contract and reports the physical footprint", () => {
        const { driver } = setup(() => "[]");
        expect(() => assertDriver(driver)).not.toThrow();
        expect(driver.metric).toBe("physical_footprint");
        expect(driver.os).toBe("macos");
    });

    it("reads every process through the helper, with start times in milliseconds", async () => {
        const { driver, state } = setup(() => procs([[1, 0, "launchd", 10], [2, 1, "Finder", 20]]));
        expect((await driver.processSnapshot()).map((p) => [p.pid, p.ppid, p.name, p.startedAt])).toEqual([[1, 0, "launchd", 10], [2, 1, "Finder", 20]]);
        expect(state.calls[0]).toMatchObject({ file: HELPER, args: ["list"] });
    });
    it("reads the footprint with the process list in one call when asked, null for what it could not read", async () => {
        const { driver, state } = setup(() => JSON.stringify([{ pid: 100, ppid: 1, name: "app", exe: "/a/app", startedAt: 5, privateBytes: 1234 }, { pid: 4, ppid: 0, name: "kernel_task", exe: "", startedAt: 1, privateBytes: null }]));
        const list = await driver.processSnapshot({ memory: true });
        expect(list.map((p) => p.privateBytes)).toEqual([1234, null]);
        expect(state.calls).toHaveLength(1);
        expect(state.calls[0].args).toEqual(["list", "--memory"]);
        expect((await driver.processSnapshot())[0]).not.toHaveProperty("privateBytes");
    });
    it("builds the helper once, on first use", async () => {
        let built = 0;
        const { driver } = setup(() => "[]", { ensureHelper: async () => (built++, HELPER) });
        await driver.processSnapshot();
        await driver.processSnapshot({ memory: true });
        expect(built).toBe(1);
    });

    it("sums the footprint of the asked pids, and says when one could not be read", async () => {
        const { driver, state } = setup(() => JSON.stringify([{ pid: 10, bytes: 100 }, { pid: 11, bytes: 50 }, { pid: 12, bytes: null }]));
        expect(await driver.memory([10, 11, 12])).toEqual({ bytes: 150, byPid: { 10: 100, 11: 50 }, partial: true });
        expect(state.calls[0].args).toEqual(["mem", 10, 11, 12]);
        expect((await setup(() => JSON.stringify([{ pid: 10, bytes: 100 }])).driver.memory([10, 13])).partial).toBe(true);
        expect(await driver.memory([])).toEqual({ bytes: 0, byPid: {}, partial: false });
    });

    it("is not quiet while another AgentMux or agent process runs, helpers included, and says which", async () => {
        const { driver } = setup(() => procs([[1, 0, "launchd", 1], [2, 1, "AgentMux", 2], [3, 2, "AgentMux Helper (Renderer)", 3], [4, 2, "claude", 4], [5, 1, "Finder", 5]]));
        const q = await driver.quiesce({ seconds: 10 });
        expect(q.ok).toBe(false);
        expect(q.reason).toMatch(/AgentMux, AgentMux Helper \(Renderer\), claude/);
    });
    it("reads the load from top, leaves out the first line that covers the time since boot, and judges the average", async () => {
        const top = (idles) => idles.map((i) => `Processes: 400 total\nCPU usage: 1.0% user, 2.0% sys, ${i}% idle\n`).join("");
        const load = (idles) => ({ file }) => (file === "top" ? top(idles) : procs([[1, 0, "launchd", 1]]));
        const busy = setup(load([10, 70, 60, 65]));
        expect((await busy.driver.quiesce({ seconds: 3 })).reason).toMatch(/averaged 35\.0% busy over 3 s \(peak 40%\)/);
        const calm = setup(load([50, 98, 85, 97, 98]));
        expect(await calm.driver.quiesce({ seconds: 4 })).toEqual({ ok: true, reason: null });
        const topCall = calm.state.calls.find((c) => c.file === "top");
        expect(topCall.args).toEqual(["-l", "5", "-n", "0", "-s", "1"]);
        expect(topCall.options.timeoutMs).toBeGreaterThan(4000);
        expect(loadFromTop("no cpu line")).toEqual([]);
        expect((await setup(({ file }) => (file === "top" ? "" : procs([[1, 0, "launchd", 1]]))).driver.quiesce({ seconds: 3 })).ok).toBe(false);
    });

    it("describes the host from what the system says and what the hosts file declares", async () => {
        const answer = "product=macOS\nversion=15.1\nbuild=24B83\ncpu=Apple M2\ncores=8\nmemory=25769803776\ndisplay=          Resolution: 2560 x 1600 Retina\n";
        const { driver } = setup(() => answer);
        expect(await driver.hostInfo({ id: "mac-1", displayScale: 2 })).toEqual({ id: "mac-1", os: "macos", osBuild: "macOS 15.1 (24B83)", hardware: { cpu: "Apple M2", cores: 8, memoryMb: 24576 }, display: { width: 2560, height: 1600, scale: 2 } });
        expect((await driver.hostInfo({ id: "mac-1", displayWidth: 1920, displayHeight: 1080 })).display).toEqual({ width: 1920, height: 1080, scale: 1 });
    });

    it("runs the host's cold step, and refuses a cold launch when it has none", async () => {
        const { driver, state } = setup(() => "");
        await driver.prepareCold({ id: "mac-1", coldCommand: ["purge-and-wait.sh", "now"] });
        expect(state.calls[0]).toMatchObject({ file: "purge-and-wait.sh", args: ["now"] });
        await expect(driver.prepareCold({ id: "mac-1" })).rejects.toThrow(/no coldCommand/);
    });

    it("asks the processes to quit with SIGTERM and reports whether they left", async () => {
        let asked = false;
        const { driver, state } = setup(({ file, args }) => {
            if (file === "/bin/sh") {
                asked = true;
                return "";
            }
            return asked ? procs([[1, 0, "launchd", 1]]) : procs([[1, 0, "launchd", 1], [100, 1, "AgentMux", 5]]);
        });
        expect(await driver.quit([100])).toBe(true);
        expect(state.calls.find((c) => c.file === "/bin/sh").args[1]).toMatch(/^kill -TERM 100 /);
        const stuck = setup(({ file }) => (file === "/bin/sh" ? "" : procs([[100, 1, "AgentMux", 5]])));
        expect(await stuck.driver.quit([100], 1000)).toBe(false);
    });
    it("ends the deepest processes first and waits until all are gone, or throws when one stays", async () => {
        let ended = false;
        const { driver, state } = setup(({ file }) => {
            if (file === "/bin/sh") {
                ended = true;
                return "";
            }
            return ended ? procs([[1, 0, "launchd", 1]]) : procs([[1, 0, "launchd", 1], [100, 1, "app", 5], [101, 100, "renderer", 6], [102, 101, "gpu", 7]]);
        });
        await driver.terminate([100, 101, 102]);
        expect(state.calls.find((c) => c.file === "/bin/sh").args[1]).toMatch(/^kill -KILL 102 101 100 /);
        const stuck = setup(({ file }) => (file === "/bin/sh" ? "" : procs([[100, 1, "app", 5]])));
        await expect(stuck.driver.terminate([100])).rejects.toThrow(/could not end: 100/);
    });

    it("builds the helper before the screen watcher starts, passes it the pids file, and tells it not to type and where to save pictures", async () => {
        const h = fakeHelper();
        let built = false;
        const { driver } = setup(() => "", { ...h.options, ensureHelper: async () => ((built = true), HELPER) });
        await driver.arm({ echo: false, evidenceDir: "/out/evidence/run-1" });
        expect(built).toBe(true);
        expect(h.given).toMatchObject({ echo: false, evidenceDir: "/out/evidence/run-1" });
        await driver.disarm();
        expect(h.stopped).toBe(true);
    });
    it("keeps the tree's pids current for the watcher and returns its window time", async () => {
        const h = fakeHelper();
        const { driver } = setup(() => "", h.options);
        const lists = [[100], [100, 101]];
        h.onWrite((n) => n === 3 && h.emit({ event: "window", t: 2500, window: 777 }));
        expect(await driver.firstWindow({ pids: async () => lists.shift() ?? [100, 101], timeoutMs: 10000 })).toBe(2500);
        expect(h.writes.slice(1, 3)).toEqual([[100], [100, 101]]);
    });
    it("says why the host cannot be watched, when the helper reports a missing permission", async () => {
        const h = fakeHelper({ readyEvent: { event: "ready", t: 1, error: "Screen Recording is not allowed for the app that started this run" } });
        const { driver } = setup(() => "", h.options);
        await expect(driver.arm()).rejects.toThrow(/cannot watch this host: Screen Recording is not allowed/);
        expect(h.stopped).toBe(true);
    });
    it("says why the helper did not start", async () => {
        const h = fakeHelper({ ready: false, exitError: "dyld: library not found" });
        const { driver } = setup(() => "", h.options);
        await expect(driver.arm()).rejects.toThrow(/did not start: dyld: library not found/);
    });
});

describe("building the helper", () => {
    it("compiles the Swift source once into a folder named by its hash, and says what is needed when it cannot", async () => {
        const calls = [];
        const exec = async (file, args) => void calls.push([file, args]);
        const root = (await import("node:fs")).mkdtempSync((await import("node:path")).join((await import("node:os")).tmpdir(), "probe-test-"));
        const out = await buildHelper({ exec, root, exists: () => false });
        expect(out).toMatch(/competitive-probe-[0-9a-f]{10}[\\/]probe$/);
        expect(calls[0][0]).toBe("xcrun");
        expect(calls[0][1].slice(0, 3)).toEqual(["swiftc", "-O", "-o"]);
        expect(calls[0][1].at(-1)).toMatch(/probe\.swift$/);
        expect(await buildHelper({ exec, root, exists: () => true })).toBe(out);
        expect(calls).toHaveLength(1);
        await expect(buildHelper({ exec: async () => Promise.reject(new Error("xcrun: no developer tools")), root, exists: () => false })).rejects.toThrow(/xcode-select --install/);
    });
});

describe("the driver chooser", () => {
    it("builds the driver of a supported system and refuses one that has none yet", async () => {
        expect(SUPPORTED).toEqual(["windows", "macos", "linux"]);
        expect((await createDriver("macos")).os).toBe("macos");
        expect((await createDriver("windows")).os).toBe("windows");
        expect((await createDriver("linux")).os).toBe("linux");
        await expect(createDriver("plan9")).rejects.toThrow(/plan9 driver is not built yet/);
    });
});
