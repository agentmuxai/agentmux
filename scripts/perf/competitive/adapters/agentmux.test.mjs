// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { assertAdapter, loadAdapter } from "../core/adapter.mjs";
import { fakeDriver } from "../core/fakes.mjs";
import { createAgentMuxAdapter, launcherIn, QUIET_SETTINGS } from "./agentmux.mjs";

const setup = (over = {}) => {
    const calls = [];
    const adapter = createAgentMuxAdapter({
        run: async (file, args) => (calls.push({ file, args }), "0.60.59\n"),
        fs: { existsSync: () => true, mkdirSync: () => {}, rmSync: (p) => calls.push({ rm: p }), writeSettings: (home, s) => (calls.push({ settings: s, home }), [`${home}/channels/settings.json`]) },
        shellEnv: { PATH: "/bin", AGENTMUX_AGENT_ID: "someone", AGENTMUX_CDP_PORT: "9333" },
        ...over,
    });
    return { adapter, calls, driver: fakeDriver() };
};

describe("the AgentMux adapter", () => {
    it("has every method of the adapter contract and loads by name", async () => {
        expect(() => assertAdapter(setup().adapter)).not.toThrow();
        expect(await loadAdapter("agentmux")).toBeTruthy();
    });
    it("finds the launcher by operating system", () => {
        expect(launcherIn("C:/Build", "windows")).toBe("C:/Build/agentmux.exe");
        expect(launcherIn("/b/AgentMux.app", "macos")).toBe("/b/AgentMux.app/Contents/MacOS/agentmux-launcher");
        expect(launcherIn("/b", "linux", () => true)).toBe("/b/agentmux.sh");
    });
    it("reads the version from the build itself, which starts nothing", async () => {
        const { adapter, calls, driver } = setup();
        expect(await adapter.version({ driver, portable: "C:/Build" })).toBe("0.60.59");
        expect(calls[0].args).toEqual(["--version"]);
    });
    it("turns telemetry and updates off in the private data folder and drops the shell's AgentMux variables", async () => {
        const { adapter, calls, driver } = setup();
        const s = await adapter.settings({ driver, portable: "C:/Build", home: "C:/run/home" });
        expect(calls.find((c) => c.settings).settings).toEqual(QUIET_SETTINGS);
        expect(s.env.AGENTMUX_HOME_OVERRIDE).toBe("C:/run/home");
        expect(s.env.AGENTMUX_AGENT_ID).toBeUndefined();
        expect(s.env.AGENTMUX_CDP_PORT).toBeUndefined();
        expect(s.settingsBeforeFirstStart).toBe(true);
    });
    it("empties the data folder for a first run, and says the settings could not come first", async () => {
        const { adapter, calls, driver } = setup();
        const s = await adapter.settings({ driver, portable: "C:/Build", home: "C:/run/home", fresh: true });
        expect(calls.find((c) => c.rm)?.rm).toBe("C:/run/home");
        expect(s.settingsBeforeFirstStart).toBe(false);
    });
    it("launches the build's own launcher with that environment, and describes the tree", async () => {
        const { adapter, driver } = setup();
        const started = await adapter.launch({ driver, portable: "C:/Build", env: { A: "1" } });
        expect(started.pid).toBe(100);
        expect(adapter.processTree({ portable: "C:/Build" }, started)).toEqual({ roots: [100], installPath: "C:/Build", daemons: ["agentmux-srv"] });
    });
    it("does not reach the agent-ready marker without the mock model, and refuses sessions", async () => {
        const { adapter } = setup();
        expect(await adapter.ready({})).toBeNull();
        await expect(adapter.session({}, 1)).rejects.toThrow(/mock model/);
    });
    it("asks the windows to close on stop when the driver can", async () => {
        const { adapter, driver } = setup();
        let asked = null;
        driver.quit = async (pids) => (asked = pids);
        await adapter.launch({ driver, portable: "C:/Build", env: {} });
        await adapter.stop({});
        expect(asked).toEqual([100]);
    });
    it("asks every window of the tree to close when the runner gives the tree", async () => {
        const { adapter, driver } = setup();
        let asked = null;
        driver.quit = async (pids) => (asked = pids);
        await adapter.launch({ driver, portable: "C:/Build", env: {} });
        await adapter.stop({ tree: [100, 101, 102] });
        expect(asked).toEqual([100, 101, 102]);
    });
    it("is never installed by the harness", async () => {
        await expect(setup().adapter.install()).rejects.toThrow(/production build/);
    });
});
