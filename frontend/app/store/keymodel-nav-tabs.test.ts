// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The tab keys act on the window tab the person is on, not the one the server has committed: a switch commits only after
 * its round trip, so a second key press inside it must start from the tab the first one asked for.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    intent: null as string | null,
    switches: [] as string[],
    reorders: [] as unknown[][],
}));

vi.mock("@/app/store/global", () => ({
    atoms: { activeTabId: () => "t1", workspace: () => ({ oid: "ws1", tabids: ["t1", "t2", "t3"], pinnedtabids: [] }) },
    MOS: {},
}));
vi.mock("@/app/store/block-component-registry", () => ({ refocusNode: vi.fn() }));
vi.mock("@/app/store/tab-actions", () => ({
    setActiveTab: (id: string) => {
        h.switches.push(id);
        h.intent = id;
    },
    switchIntentTabId: () => h.intent,
}));
vi.mock("@/layout/index", () => ({ getLayoutModelForStaticTab: () => null, NavigateDirection: {} }));
vi.mock("./pin-focus", () => ({ pinnedLayoutModelInFocus: () => undefined }));
vi.mock("./services", () => ({
    WorkspaceService: { ReorderTab: async (...args: unknown[]) => void h.reorders.push(args) },
}));

import { registerTabStrip } from "@/app/tab/tab-strip-bridge";
import { intendedTabId, moveActiveTab, switchTab } from "./keymodel-nav";

beforeEach(() => {
    h.intent = null;
    h.switches.length = 0;
    h.reorders.length = 0;
});

describe("the tab keys while a switch is in flight", () => {
    it("steps on from the tab just asked for, so two presses move two tabs", () => {
        switchTab(1);
        switchTab(1);
        expect(h.switches).toEqual(["t2", "t3"]);
    });

    it("moves the tab just asked for, not the committed one", () => {
        switchTab(1);
        moveActiveTab(1);
        expect(h.reorders).toEqual([["ws1", "t2", 2]]);
    });

    it("goes through the tab strip when it is there, so the switch can be turned back", () => {
        const picks: string[] = [];
        let on = "t1";
        const unregister = registerTabStrip({
            intended: () => on,
            select: (id) => {
                picks.push(id);
                on = id;
            },
        });
        switchTab(1);
        switchTab(-1);
        expect(picks).toEqual(["t2", "t1"]);
        expect(h.switches).toEqual([]);
        expect(intendedTabId()).toBe("t1");
        unregister();
    });
});
