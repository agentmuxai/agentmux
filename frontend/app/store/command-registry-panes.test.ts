// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Settings and Toolchain left the ☰ menu (SPEC_WORKSPACES_2026_10_23.md §3):
 * the command palette must still open them.
 */

import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    openOrFocusPaneByView: vi.fn((_view?: string) => Promise.resolve()),
    openViewForPerson: vi.fn((_view?: string, _via?: string) => Promise.resolve()),
    openSectionForPerson: vi.fn((_view?: string, _section?: string, _via?: string) => Promise.resolve()),
    openPane: vi.fn((_def?: unknown, _force?: boolean) => Promise.resolve()),
}));
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: h.openOrFocusPaneByView }));
// A bare view is opened through the resolver (deeplinks/open-view.ts).
vi.mock("@/app/deeplinks/open-view", () => ({
    openViewForPerson: (view: string, via?: string) => (h.openViewForPerson(view, via), h.openOrFocusPaneByView(view)),
    openSectionForPerson: (view: string, section: string, via?: string) => h.openSectionForPerson(view, section, via),
}));
vi.mock("@/app/store/palette-open-pane", () => ({ openPane: (def: unknown, force?: boolean) => h.openPane(def, force) }));

import { commandRegistry, registerDefaultCommands } from "./command-registry";

describe("palette commands for panes that left the ☰ menu", () => {
    registerDefaultCommands();

    it.each([
        ["app:settings", "settings"],
        ["open:toolchain", "toolchain"],
    ])("%s opens the %s pane", async (id, view) => {
        h.openOrFocusPaneByView.mockClear();
        expect(commandRegistry.run(id)).toBe(true);
        await Promise.resolve();
        expect(h.openOrFocusPaneByView).toHaveBeenCalledWith(view);
    });

    it("open:jobs (labeled Open Runs) opens the Drone pane on Runs; Shift+Enter opens a new pane", async () => {
        h.openSectionForPerson.mockClear();
        h.openPane.mockClear();
        expect(commandRegistry.run("open:jobs")).toBe(true);
        await Promise.resolve();
        expect(h.openSectionForPerson).toHaveBeenCalledWith("drone", "runs", "palette");
        await commandRegistry.get("open:jobs")!.execute({ forceNew: true });
        expect(h.openPane).toHaveBeenCalledWith({ meta: { view: "drone", "drone:section": "runs" } }, true);
        expect(commandRegistry.get("open:jobs")!.label).toBe("Open Runs");
    });

    it("lists Open Runs in the palette (same open:jobs id), and Open Drone comes from the widget bar", () => {
        const jobs = commandRegistry.get("open:jobs")!;
        expect(jobs.hidden).not.toBe(true);
        expect(jobs.category).toBe("Open");
        expect(jobs.label).toBeTruthy();
        // The Drone view's Open command: open:drone (its provider reads the widget config; a fresh install has none).
        expect(commandRegistry.get("open:drone")).toBeDefined();
    });

    it("Open Drone opens the Drone pane on Drones; Shift+Enter opens a new pane on Drones", async () => {
        h.openViewForPerson.mockClear();
        h.openPane.mockClear();
        await commandRegistry.get("open:drone")!.execute();
        expect(h.openViewForPerson).toHaveBeenCalledWith("drone", "palette");
        await commandRegistry.get("open:drone")!.execute({ forceNew: true });
        expect(h.openPane).toHaveBeenCalledWith({ meta: { view: "drone", "drone:section": "drones" } }, true);
    });
});
