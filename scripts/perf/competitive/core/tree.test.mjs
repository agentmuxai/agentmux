// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { baselineOf, keyOf, members } from "./tree.mjs";

const proc = (pid, ppid, name, startedAt, exe = `C:/other/${name}`) => ({ pid, ppid, name, exe, startedAt });

describe("members", () => {
    const snapshot = [
        proc(1, 0, "system", 0),
        proc(100, 1, "launcher.exe", 1000, "C:/Apps/Demo/launcher.exe"),
        proc(101, 100, "renderer.exe", 1010, "C:/Apps/Demo/renderer.exe"),
        proc(102, 101, "claude.exe", 1020),
        proc(200, 1, "explorer.exe", 50),
        proc(300, 1, "gateway.exe", 1500, "C:/Users/me/hermes/gateway.exe"),
        proc(301, 1, "helper.exe", 1600, "C:/Apps/Demo/helper.exe"),
    ];

    it("takes the descendants of the roots, and nothing else by default", () => {
        expect(members(snapshot, { roots: [100] }, 1000).map((p) => p.pid)).toEqual([100, 101, 102]);
    });
    it("adds what started after the launch and runs from the install folder", () => {
        expect(members(snapshot, { roots: [100], installPath: "C:\\Apps\\Demo" }, 1000).map((p) => p.pid)).toEqual([100, 101, 102, 301]);
    });
    it("takes several install folders: a packaged app and the runtime it unpacks elsewhere", () => {
        const s = [...snapshot, proc(500, 1, "gateway.exe", 1800, "D:/Data/Runtime/gateway.exe")];
        expect(members(s, { roots: [100], installPath: ["C:\\Apps\\Demo", "D:\\Data\\Runtime"] }, 1000).map((p) => p.pid)).toEqual([100, 101, 102, 301, 500]);
    });
    it("does not count a look-alike folder or a process that started before the launch", () => {
        const s = [...snapshot, proc(400, 1, "x.exe", 1700, "C:/Apps/DemoOther/x.exe"), proc(401, 1, "old.exe", 10, "C:/Apps/Demo/old.exe")];
        expect(members(s, { roots: [100], installPath: "C:/Apps/Demo" }, 1000).map((p) => p.pid)).not.toContain(400);
        expect(members(s, { roots: [100], installPath: "C:/Apps/Demo" }, 1000).map((p) => p.pid)).not.toContain(401);
    });
    it("adds a named detached daemon that started after the launch", () => {
        expect(members(snapshot, { roots: [100], daemons: ["Gateway"] }, 1000).map((p) => p.pid)).toEqual([100, 101, 102, 300]);
        expect(members(snapshot, { roots: [100], daemons: ["gateway"] }, 2000).map((p) => p.pid)).toEqual([100, 101, 102]);
    });
    it("never counts a baseline process, even when it sits under a root", () => {
        const baseline = baselineOf([snapshot[3]]);
        expect(members(snapshot, { roots: [100] }, 1000, baseline).map((p) => p.pid)).toEqual([100, 101]);
        expect(keyOf(snapshot[3])).toBe("102@1020");
    });
    it("does not follow a reused pid: a parent that started after its child is not its parent", () => {
        const s = [proc(100, 1, "launcher.exe", 1000), proc(150, 100, "child.exe", 1100), proc(160, 150, "grandchild.exe", 1050)];
        expect(members(s, { roots: [100] }, 1000).map((p) => p.pid)).toEqual([100, 150]);
    });
    it("does not take a process that reuses a root's pid for the root once the root is known", () => {
        const rule = { roots: [100], rootKeys: new Set() };
        expect(members(snapshot, rule, 1000).map((p) => p.pid)).toEqual([100, 101, 102]);
        expect([...rule.rootKeys]).toEqual(["100@1000"]);
        const reused = [proc(1, 0, "system", 0), proc(100, 1, "notepad.exe", 5000), proc(101, 100, "child.exe", 5001)];
        expect(members(reused, rule, 1000).map((p) => p.pid)).toEqual([]);
    });
    it("survives a parent loop", () => {
        const s = [proc(5, 6, "a", 1), proc(6, 5, "b", 1)];
        expect(members(s, { roots: [100] }, 0)).toEqual([]);
    });
});
