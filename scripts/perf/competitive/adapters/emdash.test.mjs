// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { assertAdapter } from "../core/adapter.mjs";
import { members } from "../core/tree.mjs";
import emdash, { createEmdashAdapter, macProgram, windowsCandidates } from "./emdash.mjs";

const ENV = { LOCALAPPDATA: "C:\\Users\\u\\AppData\\Local", ProgramFiles: "C:\\Program Files", PATH: "x" };
const EXE = "C:\\Users\\u\\AppData\\Local\\Programs\\Emdash\\Emdash.exe";
const windows = (over = {}) => ({ os: "windows", spawn: async (o) => ((windows.got = o), { pid: 50, startedAt: 1000 }), quit: async (pids) => ((windows.quit = pids), true), ...over });

describe("the Emdash adapter", () => {
    it("has every adapter method, says it is a desktop product, and says it has no agent-ready marker yet", () => {
        expect(() => assertAdapter(emdash, "emdash")).not.toThrow();
        expect(emdash.describe()).toMatchObject({ id: "emdash", kind: "desktop", agentReadyMarker: false });
    });
    it("looks for the per-user installer's folder first, then the machine-wide one, and is not found when neither has it", async () => {
        expect(windowsCandidates(ENV)).toEqual([EXE, "C:\\Program Files\\Emdash\\Emdash.exe"].map((p) => p));
        const a = createEmdashAdapter({ env: ENV, exists: (p) => p === EXE });
        expect(await a.locate({ driver: windows() })).toEqual({ exe: EXE });
        expect(await createEmdashAdapter({ env: ENV, exists: () => false }).locate({ driver: windows() })).toBeNull();
        await expect(createEmdashAdapter({ env: ENV, exists: () => false }).settings({ driver: windows() })).rejects.toThrow(/not installed/);
    });
    it("takes a program given as `exe` (a macOS app folder is its inner program)", async () => {
        const a = createEmdashAdapter({ env: ENV, exists: () => false });
        expect(await a.locate({ driver: { os: "linux" }, exe: "/opt/Emdash.AppImage" })).toEqual({ exe: "/opt/Emdash.AppImage" });
        expect((await a.locate({ driver: { os: "macos" }, exe: "/Applications/Emdash.app" })).exe).toBe(macProgram("/Applications/Emdash.app"));
    });
    it("reads the version from the program file on Windows, and needs it given elsewhere", async () => {
        const calls = [];
        const a = createEmdashAdapter({ env: ENV, exists: () => true, run: async (file, args) => (calls.push({ file, args }), "1.2.18\r\n") });
        expect(await a.version({ driver: windows() })).toBe("1.2.18");
        expect(calls[0].args.join(" ")).toContain("Emdash.exe");
        expect(await a.version({ driver: { os: "linux" }, exe: "/opt/E", version: "1.2.18" })).toBe("1.2.18");
        await expect(a.version({ driver: { os: "linux" }, exe: "/opt/E" })).rejects.toThrow(/give the Emdash version/);
    });
    it("starts the program with its telemetry switched off and the person's environment otherwise, and says its onboarding is answered by hand", async () => {
        const a = createEmdashAdapter({ env: ENV, exists: (p) => p === EXE });
        const driver = windows();
        const s = await a.settings({ driver });
        expect(s.env).toMatchObject({ TELEMETRY_ENABLED: "false", PATH: "x" });
        expect(s).toMatchObject({ firstRunQuestionsAnswered: false, settingsBeforeFirstStart: false });
        expect(await a.launch({ driver, ...s })).toEqual({ pid: 50, startedAt: 1000 });
        expect(windows.got).toMatchObject({ exe: EXE, cwd: "C:\\Users\\u\\AppData\\Local\\Programs\\Emdash" });
    });
    it("counts the program and its workers (descendants), not unrelated processes", async () => {
        const a = createEmdashAdapter({ env: ENV, exists: (p) => p === EXE });
        const driver = windows();
        await a.settings({ driver });
        const rule = a.processTree({ driver }, await a.launch({ driver }));
        expect(rule.roots).toEqual([50]);
        const snap = [
            { pid: 1, ppid: 0, name: "explorer.exe", exe: "C:\\Windows\\explorer.exe", startedAt: 1 },
            { pid: 50, ppid: 1, name: "Emdash.exe", exe: EXE, startedAt: 1000 },
            { pid: 51, ppid: 50, name: "Emdash.exe", exe: EXE, startedAt: 1100 },
            { pid: 52, ppid: 51, name: "Emdash.exe", exe: EXE, startedAt: 1200 },
            { pid: 80, ppid: 1, name: "node.exe", exe: "C:\\node\\node.exe", startedAt: 1300 },
        ];
        expect(members(snap, rule, 1000).map((p) => p.pid)).toEqual([50, 51, 52]);
    });
    it("asks the whole tree to quit when it stops, and has no sessions yet", async () => {
        const a = createEmdashAdapter({ env: ENV, exists: (p) => p === EXE });
        const driver = windows();
        await a.settings({ driver });
        await a.launch({ driver });
        await a.stop({ driver, tree: [50, 51] });
        expect(windows.quit).toEqual([50, 51]);
        await expect(a.session()).rejects.toThrow(/later stage/);
        expect(await a.ready()).toBeNull();
    });
});
