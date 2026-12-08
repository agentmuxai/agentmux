// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A fake platform driver and a fake adapter, with a clock that only moves when something sleeps, for the runner's tests.


const MB = 1024 * 1024;

/** A driver over a table of processes; `bytesOf(pid, t)` gives each process's memory at the fake time. */
export function fakeDriver(over = {}) {
    const state = { t: 100000, procs: [{ pid: 1, ppid: 0, name: "system", exe: "C:/Windows/system", startedAt: 0 }], terminated: [], quietOk: true, coldCalls: 0 };
    const driver = {
        state,
        os: "windows",
        metric: "private_working_set",
        now: () => state.t,
        sleep: async (ms) => {
            state.t += ms;
        },
        hostInfo: async () => ({ id: "fake-host", os: "windows", osBuild: "10.0.1", hardware: { cpu: "fake", cores: 4, memoryMb: 8192 }, display: { width: 1920, height: 1080, scale: 1 } }),
        quiesce: async () => (state.quietOk ? { ok: true, reason: null } : { ok: false, reason: "busy" }),
        prepareCold: async () => {
            state.coldCalls++;
        },
        spawn: async () => {
            const startedAt = state.t;
            state.procs.push({ pid: 100, ppid: 1, name: "app.exe", exe: "C:/Apps/Demo/app.exe", startedAt }, { pid: 101, ppid: 100, name: "renderer.exe", exe: "C:/Apps/Demo/renderer.exe", startedAt });
            return { pid: 100, startedAt };
        },
        processSnapshot: async () => state.procs.map((p) => ({ ...p })),
        memory: async (pids) => ({ bytes: pids.reduce((s, pid) => s + (pid === 100 ? 100 * MB : 50 * MB), 0), partial: false }),
        arm: async (options = {}) => {
            state.armed = true;
            state.armOptions = options;
        },
        disarm: async () => {
            state.armed = false;
        },
        firstWindow: async () => state.t + 900,
        firstContent: async () => state.t + 1200,
        firstEcho: async () => state.t + 1500,
        terminate: async (pids) => {
            state.terminated.push(...pids);
            state.procs = state.procs.filter((p) => !pids.includes(p.pid));
        },
        ...over,
    };
    return driver;
}

/** An adapter for the fake driver; `calls` records the order the runner used. */
export function fakeAdapter(driver, over = {}) {
    const calls = [];
    const adapter = {
        calls,
        describe: () => ({ id: "demo", kind: "desktop" }),
        locate: async () => null,
        install: async () => {},
        uninstall: async () => {},
        version: async () => "1.2.3",
        settings: async () => {
            calls.push("settings");
            return { env: { DEMO_TELEMETRY: "0" } };
        },
        launch: async () => {
            calls.push("launch");
            return driver.spawn();
        },
        ready: async (ctx, launched) => {
            calls.push("ready");
            return launched.startedAt + 2600;
        },
        processTree: () => ({ roots: [100], installPath: "C:/Apps/Demo" }),
        session: async (ctx, n, opts = {}) => {
            calls.push(`session:${n}:${opts.workload ?? "idle"}`);
            if (opts.workload) await driver.sleep(20000);
        },
        stop: async () => {
            calls.push("stop");
            await driver.terminate([100, 101]);
        },
        ...over,
    };
    return adapter;
}

export { MB };
