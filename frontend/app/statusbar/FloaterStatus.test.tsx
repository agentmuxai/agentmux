// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// One icon in the status bar for each floating pane; a click brings that floater to the front.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    entries: null as unknown as ReturnType<typeof import("solid-js").createSignal<{ label: string; windowId: string | null }[]>>,
    focusWindow: vi.fn(() => Promise.resolve({})),
    objs: {} as Record<string, unknown>,
    read: (_oref: string): unknown => undefined,
}));

vi.mock("@/store/global", () => ({
    openFloatingPaneEntriesAtom: () => h.entries[0](),
    getApi: () => ({ focusWindow: h.focusWindow }),
}));
vi.mock("./floater-read", () => ({ readObject: (oref: string) => h.read(oref) }));
vi.mock("@/app/block/pane-identity", () => ({
    blockRoleColor: (meta: { "pane:color"?: string } | undefined) => meta?.["pane:color"],
    isLightThemeActive: () => false,
}));
vi.mock("@/app/store/pane-tab-registry", () => ({
    paneTabIconFor: (view?: string) => ({ term: "terminal", browser: "globe" })[view ?? ""] ?? "square",
    paneTabLabelFor: (view?: string) => ({ term: "Terminal", browser: "Browser" })[view ?? ""] ?? "Pane",
    getPaneTab: () => undefined,
}));

import { FloaterStatus } from "./FloaterStatus";

// Reads of the shared objects are tracked, as the real ones are: a change is announced by bumping this.
const [version, bump] = createSignal(0);
h.read = (oref) => {
    version();
    return h.objs[oref];
};

/** Window `w` holds one pane whose tabs are `blocks` (a view each) and whose visible tab is `visible`. */
function hold(w: string, blocks: Record<string, Record<string, unknown>>, visible: string) {
    const ids = Object.keys(blocks);
    h.objs[`window:${w}`] = { workspaceid: `ws-${w}` };
    h.objs[`workspace:ws-${w}`] = { name: "x", activetabid: `t-${w}` };
    h.objs[`tab:t-${w}`] = { blockids: ids, layoutstate: `l-${w}` };
    h.objs[`layout:l-${w}`] = { rootnode: { id: "n", data: { blockId: visible, blockStack: ids, activeBlockId: visible } } };
    for (const id of ids) h.objs[`block:${id}`] = { meta: blocks[id] };
}

afterEach(() => {
    cleanup();
    h.objs = {};
    h.focusWindow.mockClear();
});

describe("FloaterStatus", () => {
    it("shows nothing when no pane is floating", () => {
        h.entries = createSignal([]);
        render(() => <FloaterStatus />);
        expect(screen.queryAllByRole("button")).toHaveLength(0);
    });

    it("shows one named button for each floater, and a click raises that one", async () => {
        hold("w1", { a: { view: "term" } }, "a");
        hold("w2", { b: { view: "browser", "pane:color": "#c0392b" } }, "b");
        h.entries = createSignal([
            { label: "floating-1", windowId: "w1" },
            { label: "floating-2", windowId: "w2" },
        ]);
        render(() => <FloaterStatus />);
        const buttons = screen.getAllByRole("button");
        expect(buttons.map((b) => b.getAttribute("aria-label"))).toEqual([
            "Bring floating pane to the front: Terminal, Terminal",
            "Bring floating pane to the front: Browser, Browser",
        ]);
        expect(buttons[1].querySelector("i")!.style.color).not.toBe("");
        fireEvent.click(buttons[1]);
        await waitFor(() => expect(h.focusWindow).toHaveBeenCalledWith("floating-2"));
        expect(h.focusWindow).toHaveBeenCalledTimes(1);
    });

    it("is reachable by keyboard: a button, not a div", () => {
        hold("w1", { a: { view: "term" } }, "a");
        h.entries = createSignal([{ label: "floating-1", windowId: "w1" }]);
        render(() => <FloaterStatus />);
        const button = screen.getByRole("button");
        expect(button.tagName).toBe("BUTTON");
        expect(button.getAttribute("data-tip")).toBe("Terminal — Terminal");
    });

    it("badges a floater with several tabs, and none with one", () => {
        hold("w1", { a: { view: "term" }, b: { view: "term" }, c: { view: "term" } }, "a");
        hold("w2", { d: { view: "term" } }, "d");
        h.entries = createSignal([
            { label: "floating-1", windowId: "w1" },
            { label: "floating-2", windowId: "w2" },
        ]);
        render(() => <FloaterStatus />);
        const [many, one] = screen.getAllByRole("button");
        expect(many.querySelector(".floater-chip-count")?.textContent).toBe("3");
        expect(one.querySelector(".floater-chip-count")).toBeNull();
    });

    it("follows the floater's selected tab", () => {
        hold("w1", { a: { view: "term" }, b: { view: "browser" } }, "a");
        h.entries = createSignal([{ label: "floating-1", windowId: "w1" }]);
        render(() => <FloaterStatus />);
        expect(screen.getByRole("button").getAttribute("aria-label")).toContain("Terminal");
        hold("w1", { a: { view: "term" }, b: { view: "browser" } }, "b");
        bump((n) => n + 1);
        expect(screen.getByRole("button").getAttribute("aria-label")).toContain("Browser");
    });
});
