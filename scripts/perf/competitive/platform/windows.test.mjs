// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { assertDriver } from "./driver.mjs";
import { createWindowsDriver } from "./windows.mjs";

/** A clock that moves when something sleeps, and an exec that answers from `answers(script or file, args)`. */
function setup(answer, over = {}) {
    const state = { t: 1000, calls: [] };
    const exec = async (file, args, options) => {
        const script = args.includes("-EncodedCommand") ? Buffer.from(args[args.indexOf("-EncodedCommand") + 1], "base64").toString("utf16le") : null;
        state.calls.push({ file, args, script, options });
        if (args.includes("-File") && args.includes("window")) state.t += 2000; // a watch that finds nothing runs to its own timeout
        return answer({ file, args, script });
    };
    const driver = createWindowsDriver({ exec, now: () => state.t, sleep: async (ms) => (state.t += ms), ...over });
    return { driver, state };
}

/** A stand-in for the screen helper: the test says what it reports and when. */
function fakeHelper({ ready = true } = {}) {
    const h = { writes: [], stopped: false, listener: null, hooks: [] };
    h.emit = (e) => h.listener?.(JSON.stringify(e));
    h.onWrite = (fn) => h.hooks.push(fn);
    h.options = {
        startHelper: () => ({
            onLine: (fn) => {
                h.listener = fn;
                if (ready) queueMicrotask(() => h.emit({ event: "ready", t: 1 }));
            },
            stop: () => (h.stopped = true),
        }),
        writePids: (file, list) => {
            h.writes.push(list);
            h.hooks.forEach((fn) => fn(h.writes.length));
        },
    };
    return h;
}

const procs = (list) => JSON.stringify(list.map(([pid, ppid, name, startedAt]) => ({ pid, ppid, name, exe: `C:/x/${name}`, startedAt })));

describe("the Windows driver", () => {
    it("has every method of the driver contract", () => {
        expect(() => assertDriver(setup(() => "").driver)).not.toThrow();
        expect(setup(() => "").driver.metric).toBe("private_bytes");
    });

    it("reads every process with its start time as epoch milliseconds, and accepts a lone object", async () => {
        const one = setup(() => JSON.stringify({ pid: 4, ppid: 0, name: "System", exe: null, startedAt: 5 }));
        expect(await one.driver.processSnapshot()).toEqual([{ pid: 4, ppid: 0, name: "System", exe: "", startedAt: 5 }]);
        const many = setup(() => procs([[1, 0, "a.exe", 10], [2, 1, "b.exe", 20]]));
        expect((await many.driver.processSnapshot()).map((p) => p.pid)).toEqual([1, 2]);
        expect(many.state.calls[0].script).toMatch(/Win32_Process/);
    });

    it("reads the private bytes and the working set with the process list in one call when asked", async () => {
        const { driver, state } = setup(() => JSON.stringify([{ pid: 100, ppid: 1, name: "app.exe", exe: "C:/x/app.exe", startedAt: 5, privateBytes: 1234, workingSetBytes: 77 }, { pid: 4, ppid: 0, name: "System", exe: null, startedAt: 1, privateBytes: null }]));
        const list = await driver.processSnapshot({ memory: true });
        expect(list.map((p) => p.privateBytes)).toEqual([1234, null]);
        expect(list.map((p) => p.workingSetBytes)).toEqual([77, null]);
        expect(state.calls).toHaveLength(1);
        expect(state.calls[0].script).toMatch(/Win32_PerfFormattedData_PerfProc_Process/);
        expect((await driver.processSnapshot())[0]).not.toHaveProperty("privateBytes");
    });
    it("tells the screen helper not to type and where to save its pictures, when asked", async () => {
        const h = fakeHelper();
        let given = null;
        const startHelper = (o) => ((given = o), h.options.startHelper(o));
        const { driver } = setup(() => "", { ...h.options, startHelper });
        await driver.arm({ echo: false, evidenceDir: "C:/out/evidence/run-1" });
        expect(given).toMatchObject({ echo: false, evidenceDir: "C:/out/evidence/run-1" });
        await driver.disarm();
    });
    it("sums the private bytes of the asked pids, and says when one could not be read", async () => {
        const { driver, state } = setup(() => JSON.stringify([{ pid: 10, bytes: 100 }, { pid: 11, bytes: 50 }]));
        expect(await driver.memory([10, 11])).toEqual({ bytes: 150, byPid: { 10: 100, 11: 50 }, partial: false });
        expect(state.calls[0].script).toMatch(/PrivateBytes/);
        expect(state.calls[0].script).toMatch(/IDProcess=10 OR IDProcess=11/);
        expect((await driver.memory([10, 11, 12])).partial).toBe(true);
        expect(await driver.memory([])).toEqual({ bytes: 0, byPid: {}, partial: false });
    });

    it("is not quiet while another AgentMux or agent process runs, and says which", async () => {
        const { driver } = setup(() => procs([[1, 0, "explorer.exe", 1], [2, 1, "AgentMux.exe", 2], [3, 2, "claude.exe", 3]]));
        const q = await driver.quiesce({ seconds: 10 });
        expect(q.ok).toBe(false);
        expect(q.reason).toMatch(/AgentMux\.exe, claude\.exe/);
    });
    it("is not quiet while the processor is busy on average, and is quiet when it stays low, with the load read in one process", async () => {
        const load = (samples) => ({ script }) => (/PerformanceCounter/.test(script) ? JSON.stringify(samples) : procs([[1, 0, "explorer.exe", 1]]));
        const busy = setup(load([30, 40, 35]));
        expect((await busy.driver.quiesce({ seconds: 3 })).reason).toMatch(/averaged 35\.0% busy over 3 s \(peak 40%\)/);
        expect((await busy.driver.quiesce({ seconds: 3 })).retry).toBe(true);
        const calm = setup(load([2, 15, 3, 2]));
        expect(await calm.driver.quiesce({ seconds: 4 })).toEqual({ ok: true, reason: null });
        const loads = calm.state.calls.filter((c) => /PerformanceCounter/.test(c.script ?? ""));
        expect(loads).toHaveLength(1);
        expect(loads[0].script).toContain("1..4");
        expect(loads[0].options.timeoutMs).toBeGreaterThan(4000);
    });
    it("is not quiet when the load could not be read", async () => {
        const { driver } = setup(({ script }) => (/PerformanceCounter/.test(script) ? "[]" : procs([[1, 0, "explorer.exe", 1]])));
        expect((await driver.quiesce({ seconds: 3 })).ok).toBe(false);
    });

    it("describes the host from what the system says and what the hosts file declares", async () => {
        const { driver } = setup(() => JSON.stringify({ osBuild: "Windows 11 Pro 10.0.26100", cpu: "Some CPU", cores: 16, memoryMb: 65536, width: 2560, height: 1440 }));
        const info = await driver.hostInfo({ id: "win-1", displayWidth: 1920, displayHeight: 1080, displayScale: 1.5 });
        expect(info).toEqual({ id: "win-1", os: "windows", osBuild: "Windows 11 Pro 10.0.26100", hardware: { cpu: "Some CPU", cores: 16, memoryMb: 65536 }, display: { width: 1920, height: 1080, scale: 1.5 } });
    });

    it("runs the host's cold step, and refuses a cold launch when it has none", async () => {
        const { driver, state } = setup(() => "");
        await driver.prepareCold({ id: "win-1", coldCommand: ["restore.cmd", "clean"] });
        expect(state.calls[0]).toMatchObject({ file: "restore.cmd", args: ["clean"] });
        await expect(driver.prepareCold({ id: "win-1" })).rejects.toThrow(/no coldCommand/);
    });

    it("ends the deepest processes first and waits until all are gone", async () => {
        let ended = false;
        const { driver, state } = setup(({ script }) => {
            if (/Stop-Process/.test(script)) {
                ended = true;
                return "";
            }
            return ended ? procs([[1, 0, "explorer.exe", 1]]) : procs([[1, 0, "explorer.exe", 1], [100, 1, "app.exe", 5], [101, 100, "renderer.exe", 6], [102, 101, "gpu.exe", 7]]);
        });
        await driver.terminate([100, 101, 102]);
        expect(state.calls.find((c) => /Stop-Process/.test(c.script ?? "")).script).toContain("Stop-Process -Id 102,101,100");
    });
    it("asks the windows to close and reports whether the processes left", async () => {
        let closed = false;
        const { driver, state } = setup(({ script }) => {
            if (/CloseMainWindow/.test(script)) {
                closed = true;
                return "";
            }
            return closed ? procs([[1, 0, "explorer.exe", 1]]) : procs([[1, 0, "explorer.exe", 1], [100, 1, "app.exe", 5]]);
        });
        expect(await driver.quit([100])).toBe(true);
        expect(state.calls.some((c) => /CloseMainWindow/.test(c.script ?? ""))).toBe(true);
        const stuck = setup(({ script }) => (/CloseMainWindow/.test(script) ? "" : procs([[100, 1, "app.exe", 5]])));
        expect(await stuck.driver.quit([100], 1000)).toBe(false);
    });
    it("throws when a process will not end", async () => {
        const { driver } = setup(({ script }) => (/Stop-Process/.test(script) ? "" : procs([[100, 1, "app.exe", 5]])));
        await expect(driver.terminate([100])).rejects.toThrow(/could not end: 100/);
    });

    it("arms the screen helper before the window is asked for, keeps the tree's pids current for it, and returns its time", async () => {
        const h = fakeHelper();
        const { driver } = setup(() => "", h.options);
        const lists = [[100], [100, 101]];
        h.onWrite((n) => n === 3 && h.emit({ event: "window", t: 2500, hwnd: 777 }));
        const t = await driver.firstWindow({ pids: async () => lists.shift() ?? [100, 101], timeoutMs: 10000 });
        expect(t).toBe(2500);
        expect(h.writes.slice(1, 3)).toEqual([[100], [100, 101]]);
        await driver.disarm();
        expect(h.stopped).toBe(true);
    });
    it("waits for the helper's content and echo events, and gives null for one that never came", async () => {
        const h = fakeHelper();
        const { driver } = setup(() => "", h.options);
        await driver.arm();
        h.emit({ event: "content", t: 3000 });
        expect(await driver.firstContent({ timeoutMs: 1000 })).toBe(3000);
        h.emit({ event: "echo", t: null, error: "the window could not be brought to the front, so nothing was typed" });
        expect(await driver.firstEcho({ timeoutMs: 1000 })).toBeNull();
        expect(driver.echoNote()).toBe("no echo: the window could not be brought to the front, so nothing was typed");
        h.emit({ event: "echo", t: 4000, attempts: 3 });
        expect(driver.echoNote()).toBe("the echo was answered at attempt 3");
        h.emit({ event: "echo", t: 4000, attempts: 1 });
        expect(driver.echoNote()).toBeNull();
    });
    it("gives the helper the launched process at once, before the tree's first full list", async () => {
        const h = fakeHelper();
        const spawned = { pid: 4242, once: (name, fn) => name === "spawn" && queueMicrotask(fn), unref: () => {} };
        const { driver } = setup(() => "", { ...h.options, spawnProcess: () => spawned });
        await driver.arm();
        h.writes.length = 0;
        const launched = await driver.spawn({ exe: "C:/x/app.exe" });
        expect(launched.pid).toBe(4242);
        expect(h.writes).toEqual([[4242]]);
        await driver.disarm();
    });
    it("gives up on the window at the timeout", async () => {
        const h = fakeHelper();
        const { driver } = setup(() => "", h.options);
        expect(await driver.firstWindow({ pids: async () => [100], timeoutMs: 3000 })).toBeNull();
    });
    it("says why the helper did not start", async () => {
        const h = fakeHelper({ ready: false });
        const { driver } = setup(() => "", h.options);
        const failing = driver.arm();
        h.emit({ event: "exit", t: null, error: "Add-Type failed" });
        await expect(failing).rejects.toThrow(/did not start: Add-Type failed/);
    });
    it("has no content or echo time when the helper was never armed", async () => {
        const { driver } = setup(() => "");
        expect(await driver.firstContent({ timeoutMs: 1000 })).toBeNull();
        expect(await driver.firstEcho({ timeoutMs: 1000 })).toBeNull();
    });
});

describe("the screen helper's script", () => {
    // The C# source sits in a double-quoted here-string, where PowerShell reads a backtick as an escape (`a is a bell, `n a newline) and a
    // dollar sign as a variable: either one breaks the compile on a Windows host, and nothing else here compiles it.
    it("asks for the character twice, retries once the window settles again, and keeps the pointer out of the picture", () => {
        const text = readFileSync(new URL("./windows/probe.ps1", import.meta.url), "utf8");
        expect(text.match(/SendWait\("x"\)/g)).toHaveLength(2);
        expect(text).toContain("did not follow the character a second time");
        expect(text).toContain("[System.Windows.Forms.Cursor]::Position");
    });
    it("accepts an echo only when erasing the character puts the changed cells back", () => {
        const text = readFileSync(new URL("./windows/probe.ps1", import.meta.url), "utf8");
        expect(text).toContain("{BACKSPACE}");
        expect(text).toMatch(/\[Probe\]::Reverted\(/);
        expect(text).toContain("did not go back when it was erased");
    });
    it("has no backtick or dollar sign inside its C# here-string", () => {
        const text = readFileSync(new URL("./windows/probe.ps1", import.meta.url), "utf8").replace(/\r\n/g, "\n");
        const start = text.indexOf('-TypeDefinition @"\n');
        const end = text.indexOf('\n"@', start);
        expect(start).toBeGreaterThan(0);
        expect(end).toBeGreaterThan(start);
        const body = text.slice(start, end);
        expect(body).not.toMatch(/[`$]/);
    });
});
