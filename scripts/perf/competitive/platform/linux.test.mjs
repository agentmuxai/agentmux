// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { execFileSync, spawnSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { assertDriver } from "./driver.mjs";
import { busyBetween, createLinuxDriver, parsePss, parseStat, realProc } from "./linux.mjs";

const stat = (pid, comm, ppid, startTicks) => `${pid} (${comm}) S ${ppid} ${pid} ${pid} 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 ${startTicks} 1000000 500 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0`;

/** A fake /proc: `procs` is { pid: { comm, ppid, ticks, exe, pss } }; `uptime` seconds at the time of the first read. */
function fakeProc(procs, { uptime = 1000, files = {} } = {}) {
    const state = { procs };
    return {
        state,
        pids: () => Object.keys(state.procs).map(Number),
        read: (pid, file) => {
            const p = state.procs[pid];
            if (!p) return null;
            if (file === "stat") return stat(pid, p.comm, p.ppid, p.ticks);
            if (file === "smaps_rollup") return p.pss == null ? null : `55d4c0000000-7ffd Rollup 0 0 0 0\nRss:  ${p.pss + 100} kB\nPss:  ${p.pss} kB\nPss_Anon: 5 kB\n`;
            return null;
        },
        exe: (pid) => state.procs[pid]?.exe ?? null,
        readSystem: (file) => (file === "uptime" ? `${uptime}.50 4000.00\n` : (files[file] ?? null)),
    };
}

function setup(procs, over = {}) {
    const state = { t: 1_000_000_000, calls: [] };
    const proc = fakeProc(procs, over.procOptions);
    const driver = createLinuxDriver({ proc, now: () => state.t, sleep: async (ms) => (state.t += ms), exec: async (file, args) => (state.calls.push({ file, args }), over.exec?.(file, args) ?? ""), kill: over.kill ?? (() => {}), ...over.driver });
    return { driver, state, proc };
}

const P = (comm, ppid, ticks, exe, pss) => ({ comm, ppid, ticks, exe, pss });

describe("reading /proc", () => {
    it("parses a stat line whose name holds spaces and brackets", () => {
        expect(parseStat(stat(7, "Web Content (x)", 3, 4242))).toEqual({ comm: "Web Content (x)", ppid: 3, startTicks: 4242 });
        expect(parseStat("")).toBeNull();
        expect(parseStat("garbage")).toBeNull();
    });
    it("reads the proportional set size in bytes", () => {
        expect(parsePss("Rss: 10 kB\nPss:     2048 kB\n")).toBe(2048 * 1024);
        expect(parsePss("nothing")).toBeNull();
        expect(parsePss(null)).toBeNull();
    });
    it("works out the busy share between two readings of the processor line, iowait counted as idle", () => {
        expect(busyBetween("cpu  100 0 100 800 0 0 0 0", "cpu  150 0 150 900 0 0 0 0")).toBe(50);
        expect(busyBetween("cpu  100 0 100 800 0 0 0 0", "cpu  100 0 100 900 100 0 0 0")).toBe(0);
        expect(busyBetween("cpu  1 0 0 1 0 0 0 0", "cpu  1 0 0 1 0 0 0 0")).toBeNull();
        expect(busyBetween("", "")).toBeNull();
    });
});

describe("the Linux driver", () => {
    it("has every method of the driver contract and reports the proportional set size", () => {
        const { driver } = setup({});
        expect(() => assertDriver(driver)).not.toThrow();
        expect(driver.metric).toBe("pss");
        expect(driver.os).toBe("linux");
    });

    it("lists processes with their file's name, parent and a start time that is the same in every snapshot", async () => {
        const { driver, state } = setup({ 1: P("systemd", 0, 10, "/usr/lib/systemd/systemd"), 50: P("agentmux-launch", 1, 5000, "/opt/AgentMux/agentmux-launcher"), 60: P("kworker/0:1", 2, 20, null) });
        const a = await driver.processSnapshot();
        state.t += 5000;
        const b = await driver.processSnapshot();
        expect(a).toEqual(b);
        const launcher = a.find((p) => p.pid === 50);
        expect(launcher).toMatchObject({ ppid: 1, name: "agentmux-launcher", exe: "/opt/AgentMux/agentmux-launcher" });
        expect(a.find((p) => p.pid === 60).name).toBe("kworker/0:1");
        // boot = now - 1000.5 s; the process started 5000 ticks (50 s) after boot, rounded up to the end of its tick
        expect(launcher.startedAt).toBe(1_000_000_000 - 1_000_500 + 50_010);
        expect(launcher).not.toHaveProperty("privateBytes");
    });
    it("a process that started just before the launch is never taken for one that started after it", async () => {
        const { driver, state } = setup({ 9: P("early", 1, 99_000, "/x/early") }, { procOptions: { uptime: 1000 } });
        const p = (await driver.processSnapshot())[0];
        const launchAt = state.t; // the same instant as the uptime reading
        expect(p.startedAt).toBeGreaterThanOrEqual(launchAt - 1_000_500 + 990_000);
    });
    it("reads the PSS with the process list in one pass, null for what cannot be read", async () => {
        const { driver } = setup({ 10: P("app", 1, 100, "/a/app", 2048), 11: P("other", 1, 100, "/a/other", null) });
        expect((await driver.processSnapshot({ memory: true })).map((p) => p.privateBytes)).toEqual([2048 * 1024, null]);
    });
    it("sums the PSS of the asked pids and says when one could not be read", async () => {
        const { driver } = setup({ 10: P("a", 1, 1, "/a", 100), 11: P("b", 1, 1, "/b", 50), 12: P("c", 1, 1, "/c", null) });
        expect(await driver.memory([10, 11])).toEqual({ bytes: 150 * 1024, byPid: { 10: 100 * 1024, 11: 50 * 1024 }, partial: false });
        expect((await driver.memory([10, 11, 12, 13])).partial).toBe(true);
        expect(await driver.memory([])).toEqual({ bytes: 0, byPid: {}, partial: false });
    });

    it("is not quiet while another AgentMux or agent process runs, helpers included", async () => {
        const { driver } = setup({ 1: P("systemd", 0, 1, "/sbin/init"), 2: P("agentmux", 1, 2, "/opt/AgentMux/agentmux"), 3: P("claude", 2, 3, "/home/u/claude") });
        const q = await driver.quiesce({ seconds: 5 });
        expect(q.ok).toBe(false);
        expect(q.reason).toMatch(/agentmux, claude/);
    });
    it("judges the processor's load from /proc/stat once a second", async () => {
        const readings = ["cpu  0 0 0 100 0 0 0 0", "cpu  50 0 0 150 0 0 0 0", "cpu  80 0 0 220 0 0 0 0", "cpu  85 0 0 315 0 0 0 0"];
        let i = 0;
        const busy = setup({ 1: P("systemd", 0, 1, "/sbin/init") }, {});
        busy.proc.readSystem = (f) => (f === "uptime" ? "10.0 1.0" : f === "stat" ? readings[Math.min(i++, readings.length - 1)] : null);
        const r = await busy.driver.quiesce({ seconds: 3 });
        expect(r.ok).toBe(false);
        expect(r.reason).toMatch(/averaged 28\.3% busy over 3 s/);
        const calm = setup({ 1: P("systemd", 0, 1, "/sbin/init") });
        let n = 0;
        calm.proc.readSystem = (f) => (f === "uptime" ? "10.0 1.0" : f === "stat" ? `cpu  ${n++} 0 0 ${n * 1000} 0 0 0 0` : null);
        expect(await calm.driver.quiesce({ seconds: 4 })).toEqual({ ok: true, reason: null });
        const none = setup({ 1: P("systemd", 0, 1, "/sbin/init") });
        none.proc.readSystem = (f) => (f === "uptime" ? "10.0 1.0" : null);
        expect((await none.driver.quiesce({ seconds: 3 })).ok).toBe(false);
    });

    it("describes the host from /proc and /etc and what the hosts file declares", async () => {
        const files = { "/etc/os-release": 'NAME="Debian"\nPRETTY_NAME="Debian GNU/Linux 12 (bookworm)"\n', cpuinfo: "processor\t: 0\nmodel name\t: Test CPU @ 3GHz\nprocessor\t: 1\nmodel name\t: Test CPU @ 3GHz\n", meminfo: "MemTotal:       16777216 kB\n", "sys/kernel/osrelease": "6.1.0-test\n" };
        const { driver } = setup({}, { procOptions: { files }, exec: () => "1920x1080\n" });
        expect(await driver.hostInfo({ id: "lin-1", displayScale: 1 })).toEqual({ id: "lin-1", os: "linux", osBuild: "Debian GNU/Linux 12 (bookworm), kernel 6.1.0-test", hardware: { cpu: "Test CPU @ 3GHz", cores: 2, memoryMb: 16384 }, display: { width: 1920, height: 1080, scale: 1 } });
        const declared = setup({}, { procOptions: { files }, exec: () => Promise.reject(new Error("no display")) });
        expect((await declared.driver.hostInfo({ id: "lin-1", displayWidth: 2560, displayHeight: 1440 })).display).toEqual({ width: 2560, height: 1440, scale: 1 });
        expect((await declared.driver.hostInfo({ id: "lin-1" })).display).toEqual({ width: null, height: null, scale: 1 });
    });

    it("runs the host's cold step, and refuses a cold launch when it has none", async () => {
        const { driver, state } = setup({});
        await driver.prepareCold({ id: "lin-1", coldCommand: ["restore.sh", "clean"] });
        expect(state.calls[0]).toEqual({ file: "restore.sh", args: ["clean"] });
        await expect(driver.prepareCold({ id: "lin-1" })).rejects.toThrow(/no coldCommand/);
    });

    it("asks the processes to quit with SIGTERM and reports whether they left", async () => {
        const sent = [];
        const { driver, proc } = setup({ 100: P("app", 1, 5, "/a/app") }, { kill: (pid, sig) => (sent.push([pid, sig]), delete proc.state.procs[pid]) });
        expect(await driver.quit([100])).toBe(true);
        expect(sent).toEqual([[100, "SIGTERM"]]);
        const stuck = setup({ 100: P("app", 1, 5, "/a/app") });
        expect(await stuck.driver.quit([100], 1000)).toBe(false);
    });
    it("ends the deepest processes first, and throws when one stays", async () => {
        const order = [];
        const { driver, proc } = setup({ 100: P("app", 1, 5, "/a/app"), 101: P("renderer", 100, 6, "/a/r"), 102: P("gpu", 101, 7, "/a/g") }, { kill: (pid, sig) => (order.push([pid, sig]), delete proc.state.procs[pid]) });
        await driver.terminate([100, 101, 102]);
        expect(order).toEqual([[102, "SIGKILL"], [101, "SIGKILL"], [100, "SIGKILL"]]);
        await expect(setup({ 100: P("app", 1, 5, "/a/app") }).driver.terminate([100])).rejects.toThrow(/could not end: 100/);
    });
});

describe("the real /proc", () => {
    const linux = process.platform === "linux";
    it.runIf(linux)("lists this very process with a name, a parent and a plausible PSS", async () => {
        const driver = createLinuxDriver();
        const me = (await driver.processSnapshot({ memory: true })).find((p) => p.pid === process.pid);
        expect(me.name).toMatch(/node/);
        expect(me.ppid).toBeGreaterThan(0);
        expect(Math.abs(me.startedAt - (Date.now() - process.uptime() * 1000))).toBeLessThan(5000);
        expect(me.privateBytes).toBeGreaterThan(5 * 1024 * 1024);
        expect((await driver.memory([process.pid])).partial).toBe(false);
        expect(realProc.exe(process.pid)).toBeTruthy();
    });
});

describe("the window helper", () => {
    const probe = join(dirname(fileURLToPath(import.meta.url)), "linux", "probe.py");
    const hasPython = spawnSync("python3", ["--version"]).status === 0;
    it.runIf(hasPython)("compiles, and says plainly that there is no display when started without one", () => {
        execFileSync("python3", ["-m", "py_compile", probe], { stdio: "ignore" });
        const r = spawnSync("python3", [probe, "watch", "--pids-file", "/nonexistent"], { env: { PATH: process.env.PATH }, encoding: "utf8" });
        const ready = JSON.parse(r.stdout.trim().split("\n")[0]);
        expect(ready.event).toBe("ready");
        expect(ready.error).toMatch(/no X display/);
    });
});
