// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { MENU_ICON } from "@/app/util/menu-icons";
import { buildWidgetOpenActions } from "./action-widgets-menu";

const openNewWindowWithView = vi.fn();
const rpcCall = vi.fn();
const openViewInNewTab = vi.fn();
const openOrFocusPaneByView = vi.fn();
const caps = { multiWindow: true };

vi.mock("@/app/store/block-layout-actions", () => ({}));
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: (...args: unknown[]) => openOrFocusPaneByView(...args) }));
vi.mock("@/store/global", () => ({
    atoms: { activeTabId: () => "tab-this-window", staticTabId: () => "tab-window-start" },
    getApi: () => ({ openNewWindowWithView }),
}));
vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: { rpcCall: (...args: unknown[]) => rpcCall(...args) },
}));
vi.mock("@/util/host-caps", () => ({
    hostHas: (cap: string) => cap === "multiWindow" && caps.multiWindow,
}));
// The new window inherits this window's appearance; here it just opens.
vi.mock("@/app/store/window-appearance", () => ({
    openWindowInheriting: (open: () => Promise<string>) => open(),
    currentWindowTheme: () => "omarchy-anduril-bluechip",
    settledWindowTheme: () => "omarchy-anduril-bluechip",
}));
vi.mock("@/app/tab/tab-presets", () => ({
    openViewInNewTab: (...args: unknown[]) => openViewInNewTab(...args),
}));

function widget(overrides: Partial<WidgetConfigType> = {}): WidgetConfigType {
    return {
        "display:order": 0,
        "display:pinned": false,
        icon: "circle",
        label: "Widget",
        blockdef: { meta: { view: "browser" } },
        ...overrides,
    } as WidgetConfigType;
}

describe("buildWidgetOpenActions", () => {
    it("returns an empty array when the widget doesn't resolve", () => {
        expect(buildWidgetOpenActions("nope", {})).toEqual([]);
    });

    it("returns an empty array when the widget has no resolvable view", () => {
        const wmap = { "defwidget@browser": widget({ blockdef: {} }) };
        expect(buildWidgetOpenActions("browser", wmap)).toEqual([]);
    });

    it("returns exactly the three open actions, in order, for a leaf widget", () => {
        const wmap = { "defwidget@browser": widget() };
        const actions = buildWidgetOpenActions("browser", wmap);
        expect(actions.map((a) => a.label)).toEqual([
            "Open in New Window",
            "Open in Floating Pane",
            "Open in New Tab",
        ]);
        expect(actions.map((a) => a.icon)).toEqual([
            MENU_ICON.open,
            MENU_ICON.floatingPane,
            MENU_ICON.open,
        ]);
    });

    it("'Open in New Window' calls getApi().openNewWindowWithView with the resolved view + meta", () => {
        const wmap = { "defwidget@terminal": widget({ blockdef: { meta: { view: "term" } } }) };
        buildWidgetOpenActions("terminal", wmap)[0].run();
        expect(openNewWindowWithView).toHaveBeenCalledWith("term", { view: "term" });
    });

    it("'Open in Floating Pane' calls pane.open with floating: true, in the tab being looked at", () => {
        const wmap = { "defwidget@editor": widget({ blockdef: { meta: { view: "editor" } } }) };
        buildWidgetOpenActions("editor", wmap)[1].run();
        expect(rpcCall).toHaveBeenCalledWith(
            "pane.open",
            { view: "editor", meta: { view: "editor" }, floating: true, tab_id: "tab-this-window" },
            {}
        );
    });

    it("'Open in New Tab' calls openViewInNewTab with the resolved view + meta", () => {
        const wmap = { "defwidget@sysinfo": widget({ blockdef: { meta: { view: "sysinfo" } } }) };
        buildWidgetOpenActions("sysinfo", wmap)[2].run();
        expect(openViewInNewTab).toHaveBeenCalledWith("sysinfo", { view: "sysinfo" });
    });

    it("leads the Factory widget's actions with 'New factory', which opens the pane at its picker", () => {
        const blockdef = { meta: { view: "factory" } };
        const wmap = { "defwidget@factory": widget({ blockdef }) };
        const actions = buildWidgetOpenActions("factory", wmap);
        expect(actions.map((a) => a.label)).toEqual(["New factory", "Open in New Window", "Open in Floating Pane", "Open in New Tab"]);
        actions[0].run();
        expect(openOrFocusPaneByView).toHaveBeenCalledWith("factory", blockdef, { "factory:new": "1" });
    });

    it("keeps 'New factory' on a host without multiWindow", () => {
        caps.multiWindow = false;
        try {
            const wmap = { "defwidget@factory": widget({ blockdef: { meta: { view: "factory" } } }) };
            expect(buildWidgetOpenActions("factory", wmap).map((a) => a.label)).toEqual(["New factory", "Open in New Tab"]);
        } finally {
            caps.multiWindow = true;
        }
    });

    it("offers only 'Open in New Tab' on a host without multiWindow", () => {
        caps.multiWindow = false;
        try {
            const wmap = { "defwidget@browser": widget() };
            expect(buildWidgetOpenActions("browser", wmap).map((a) => a.label)).toEqual(["Open in New Tab"]);
        } finally {
            caps.multiWindow = true;
        }
    });
});
