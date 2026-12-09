// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { assertAdapter } from "../core/adapter.mjs";
import { members } from "../core/tree.mjs";
import warp, { createWarpAdapter, macProgram, windowsCandidates } from "./warp.mjs";

const ENV = { LOCALAPPDATA: "C:\\Users\\u\\AppData\\Local", ProgramFiles: "C:\\Program Files", PATH: "x" };
const EXE = "C:\\Users\\u\\AppData\\Local\\Programs\\Warp\\warp.exe";
const windows = (over = {}) => ({ os: "windows", spawn: async (o) => ((windows.got = o), { pid: 60, startedAt: 1000 }), quit: async (pids) => ((windows.quit = pids), true), ...over });

describe("the Warp adapter", () => {
    it("has every adapter method, says it is a desktop product, and says it has no agent-ready marker yet", () => {
        expect(() => assertAdapter(warp, "warp")).not.toThrow();
        expect(warp.describe()).toMatchObject({ id: "warp", name: "Warp", kind: "desktop", agentReadyMarker: false });
    });
    it("looks for the per-user installer's folder first, then the machine-wide one, and is not found when neither has it", async () => {
        expect(windowsCandidates(ENV)).toEqual([EXE, "C:\\Program Files\\Warp\\warp.exe"]);
        expect(await createWarpAdapter({ env: ENV, exists: (p) => p === EXE }).locate({ driver: windows() })).toEqual({ exe: EXE });
        const none = createWarpAdapter({ env: ENV, exists: () => false });
        expect(await none.locate({ driver: windows() })).toBeNull();
        await expect(none.settings({ driver: windows() })).rejects.toThrow(/Warp is not installed/);
    });
    it("takes a program given as `exe` (a macOS app folder is its inner program)", async () => {
        const a = createWarpAdapter({ env: ENV, exists: () => false });
        expect(await a.locate({ driver: { os: "linux" }, exe: "/opt/warp-terminal/warp" })).toEqual({ exe: "/opt/warp-terminal/warp" });
        expect((await a.locate({ driver: { os: "macos" }, exe: "/Applications/Warp.app" })).exe).toBe(macProgram("/Applications/Warp.app"));
    });
    it("reads the version from the program file on Windows, and needs it given elsewhere", async () => {
        const calls = [];
        const a = createWarpAdapter({ env: ENV, exists: () => true, run: async (file, args) => (calls.push({ file, args }), "0.2026.12.02\r\n") });
        expect(await a.version({ driver: windows() })).toBe("0.2026.12.02");
        expect(calls[0].args.join(" ")).toContain("warp.exe");
        await expect(a.version({ driver: { os: "linux" }, exe: "/opt/w" })).rejects.toThrow(/give the Warp version/);
    });
    it("starts the program with the person's environment unchanged (no telemetry switch exists) and says its onboarding is answered by hand", async () => {
        const a = createWarpAdapter({ env: ENV, exists: (p) => p === EXE });
        const driver = windows();
        const s = await a.settings({ driver });
        expect(s.env).toEqual(ENV);
        expect(s).toMatchObject({ firstRunQuestionsAnswered: false, settingsBeforeFirstStart: false, settingsFiles: [] });
        expect(await a.launch({ driver, ...s })).toEqual({ pid: 60, startedAt: 1000 });
        expect(windows.got).toMatchObject({ exe: EXE, cwd: "C:\\Users\\u\\AppData\\Local\\Programs\\Warp" });
    });
    it("counts the program and what it starts (its shell and console host), not unrelated processes", async () => {
        const a = createWarpAdapter({ env: ENV, exists: (p) => p === EXE });
        const driver = windows();
        await a.settings({ driver });
        const rule = a.processTree({ driver }, await a.launch({ driver }));
        expect(rule.roots).toEqual([60]);
        const snap = [
            { pid: 1, ppid: 0, name: "explorer.exe", exe: "C:\\Windows\\explorer.exe", startedAt: 1 },
            { pid: 60, ppid: 1, name: "warp.exe", exe: EXE, startedAt: 1000 },
            { pid: 61, ppid: 60, name: "OpenConsole.exe", exe: "C:\\Windows\\System32\\OpenConsole.exe", startedAt: 1100 },
            { pid: 62, ppid: 61, name: "pwsh.exe", exe: "C:\\Program Files\\PowerShell\\7\\pwsh.exe", startedAt: 1200 },
            { pid: 80, ppid: 1, name: "node.exe", exe: "C:\\node\\node.exe", startedAt: 1300 },
        ];
        expect(members(snap, rule, 1000).map((p) => p.pid)).toEqual([60, 61, 62]);
    });
    it("asks the whole tree to quit when it stops, and has no sessions yet", async () => {
        const a = createWarpAdapter({ env: ENV, exists: (p) => p === EXE });
        const driver = windows();
        await a.settings({ driver });
        await a.launch({ driver });
        await a.stop({ driver, tree: [60, 62] });
        expect(windows.quit).toEqual([60, 62]);
        await expect(a.session()).rejects.toThrow(/later stage/);
        expect(await a.ready()).toBeNull();
    });
});
