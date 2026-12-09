// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { assertAdapter } from "../core/adapter.mjs";
import { members } from "../core/tree.mjs";
import hermes, { createHermesDesktopAdapter, macProgram, parsePackage } from "./hermes-desktop.mjs";

const PACKAGE = { name: "NousResearch.HermesAgent", version: "1.0.0.0", installLocation: "C:\\Program Files\\WindowsApps\\NousResearch.HermesAgent_1.0.0.0_x64__abc", family: "NousResearch.HermesAgent_abc", appId: "App" };
const windows = (over = {}) => ({ os: "windows", spawn: async (o) => ((windows.got = o), { pid: 50, startedAt: 1000 }), quit: async () => true, ...over });
const finder = (pkg = PACKAGE) => async (file) => (file === "powershell.exe" ? (pkg ? JSON.stringify(pkg) : "") : "Hermes Agent 1.0.0\nmore");

describe("the Hermes Desktop adapter", () => {
    it("has every adapter method and says it is a desktop product", () => {
        expect(() => assertAdapter(hermes, "hermes-desktop")).not.toThrow();
        expect(hermes.describe()).toMatchObject({ id: "hermes-desktop", kind: "desktop" });
    });
    it("finds the installed Windows package by its name, and says so when there is none", async () => {
        const a = createHermesDesktopAdapter({ run: finder() });
        expect(await a.locate({ driver: windows() })).toEqual({ package: PACKAGE });
        expect(await a.version({ driver: windows() })).toBe("1.0.0.0");
        expect(await createHermesDesktopAdapter({ run: finder(null) }).locate({ driver: windows() })).toBeNull();
        await expect(createHermesDesktopAdapter({ run: finder(null) }).settings({ driver: windows() })).rejects.toThrow(/not installed/);
        expect(parsePackage("  ")).toBeNull();
    });
    it("takes a program given as `exe` (an AppImage, a macOS app folder), and reads its version", async () => {
        const a = createHermesDesktopAdapter({ run: finder(), env: {} });
        expect(await a.locate({ driver: { os: "linux" }, exe: "/opt/Hermes.AppImage" })).toEqual({ exe: "/opt/Hermes.AppImage" });
        expect(await a.version({ driver: { os: "linux" }, exe: "/opt/Hermes.AppImage" })).toBe("Hermes Agent 1.0.0");
        expect((await a.locate({ driver: { os: "macos" }, exe: "/Applications/Hermes Agent.app" })).exe).toBe(macProgram("/Applications/Hermes Agent.app"));
        expect(await a.locate({ driver: { os: "linux" } })).toBeNull();
    });
    it("starts a Windows package through its package identity, not as a program, and gives the product's own data folder no run folder", async () => {
        const a = createHermesDesktopAdapter({ run: finder() });
        const driver = windows();
        const s = await a.settings({ driver, home: "C:\\run" });
        expect(s).toMatchObject({ env: {}, firstRunQuestionsAnswered: false, settingsBeforeFirstStart: false });
        const started = await a.launch({ driver, ...s });
        expect(windows.got).toEqual({ exe: "explorer.exe", args: ["shell:AppsFolder\\NousResearch.HermesAgent_abc!App"] });
        expect(started).toEqual({ pid: 50, startedAt: 1000 });
    });
    it("counts the processes that start after the launch from the package's folders and the product's data folders, the gateway among them", async () => {
        const a = createHermesDesktopAdapter({ run: finder(), env: { LOCALAPPDATA: "C:\\Users\\u\\AppData\\Local" } });
        const driver = windows();
        await a.settings({ driver });
        const rule = a.processTree({ driver }, await a.launch({ driver }));
        expect(rule.roots).toEqual([50]);
        const snap = [
            { pid: 1, ppid: 0, name: "explorer.exe", exe: "C:\\Windows\\explorer.exe", startedAt: 1 },
            { pid: 60, ppid: 4, name: "Hermes.exe", exe: `${PACKAGE.installLocation}\\Hermes.exe`, startedAt: 1100 },
            { pid: 61, ppid: 60, name: "Hermes.exe", exe: `${PACKAGE.installLocation}\\Hermes.exe`, startedAt: 1110 },
            { pid: 70, ppid: 60, name: "python.exe", exe: "C:\\Users\\u\\AppData\\Local\\hermes\\runtime\\python.exe", startedAt: 1200 },
            { pid: 80, ppid: 1, name: "python.exe", exe: "C:\\Python\\python.exe", startedAt: 1300 },
        ];
        expect(members(snap, rule, 1000).map((p) => p.pid)).toEqual([60, 61, 70]);
    });
    it("runs a given program with the run's own data folder for the product, and quits the whole tree to stop", async () => {
        const a = createHermesDesktopAdapter({ run: finder(), env: { PATH: "/usr/bin" } });
        const calls = [];
        const driver = { os: "linux", spawn: async (o) => (calls.push(o), { pid: 7, startedAt: 5 }), quit: async (pids) => calls.push(["quit", pids]) };
        const s = await a.settings({ driver, exe: "/opt/Hermes.AppImage", home: "/run/home" });
        expect(s.env).toMatchObject({ PATH: "/usr/bin", HERMES_HOME: "/run/home/hermes" });
        await a.launch({ driver, exe: "/opt/Hermes.AppImage", ...s });
        expect(calls[0]).toMatchObject({ exe: "/opt/Hermes.AppImage" });
        expect(a.processTree({ driver, home: "/run/home" }, { pid: 7 }).installPath).toEqual(["/run/home/hermes"]);
        await a.stop({ driver, tree: [7, 8] });
        expect(calls[1]).toEqual(["quit", [7, 8]]);
    });
    it("is not installed by the harness, and its sessions are a later stage", async () => {
        await expect(hermes.install()).rejects.toThrow(/installed by a person/);
        await expect(hermes.session()).rejects.toThrow(/later stage/);
    });
});
