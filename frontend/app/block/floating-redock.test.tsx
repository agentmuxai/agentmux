// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    instances: [] as { label: string; windowId: string | null }[],
    listFails: false,
    workspace: { oid: "fws" } as { oid: string } | undefined,
    activeTab: "ftab" as string | undefined,
    objects: new Map<string, unknown>(),
    reloads: [] as string[],
    redocks: [] as unknown[][],
    redockFails: false,
    // What srv answers a redock with; a plain `{ redocked: true }` when unset.
    answer: undefined as unknown,
    guard: (() => false) as () => boolean,
    focused: [] as string[],
    closed: [] as string[],
    // The saga takes the pane out of the floater's tab, as srv does.
    emptiesTab: false,
    // What the backend holds for the floater's tab when this window's copy of it is behind (the event stream has not delivered the emptied tab yet).
    backendTab: undefined as unknown,
    // What the guard read at each step (the saga calls and the focus call).
    guardAt: [] as string[],
    // What the Editors answer before a move: false when the person keeps their unsaved text.
    moveAllowed: true,
    askedAbout: [] as string[][],
}));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({
    askBeforeMoving: async (blockIds: string[]) => {
        hub.askedAbout.push(blockIds);
        return hub.moveAllowed;
    },
    blocksOfTab: () => ["b1"],
}));

vi.mock("@/store/global", () => ({
    atoms: { workspace: () => hub.workspace, activeTabId: () => hub.activeTab },
    getApi: () => ({
        listWindowInstances: async () => {
            if (hub.listFails) throw new Error("no host");
            return hub.instances;
        },
        closeWindowByLabel: async (label: string) => {
            hub.closed.push(label);
        },
        focusWindow: async (label: string) => {
            hub.focused.push(label);
            hub.guardAt.push("focus:" + hub.guard());
        },
    }),
}));
vi.mock("@/app/store/mos", () => ({
    makeORef: (t: string, id: string) => `${t}:${id}`,
    reloadMuxObject: async (oref: string) => {
        hub.reloads.push(oref);
        if (oref === "tab:ftab" && hub.backendTab === "throw") throw new Error("backend down");
        if (oref === "tab:ftab" && hub.backendTab !== undefined) return hub.backendTab;
        const o = hub.objects.get(oref);
        if (!o) throw new Error("missing " + oref);
        return o;
    },
    getObjectValue: (oref: string) => hub.objects.get(oref),
}));
// No layout for the floater's tab: every block is a one-tab pane (floater-panes.ts).
vi.mock("@/layout/lib/layoutModelHooks", () => ({ getLayoutModelForTabById: () => undefined }));
vi.mock("@/app/store/services", () => ({
    WorkspaceService: {
        RedockFloatingPane: async (...args: unknown[]) => {
            hub.redocks.push(args);
            hub.guardAt.push("saga:" + hub.guard());
            if (hub.redockFails) throw new Error("saga");
            if (hub.emptiesTab) hub.objects.set("tab:ftab", { blockids: [] });
            return hub.answer ?? { redocked: true };
        },
    },
}));

import { redockInProgress } from "@/app/workspace/floating-redock-guard";
import { FloatingRedockButton, findRedockTarget, pickRedockTarget, redockFloaterInto, redockThisFloater } from "./floating-redock";

const setLabel = (label: string) => window.history.replaceState({}, "", `/?windowLabel=${label}`);

beforeEach(() => {
    hub.instances = [{ label: "main", windowId: "w-main" }, { label: "floating-1", windowId: "w-f" }];
    hub.listFails = false;
    hub.workspace = { oid: "fws" };
    hub.activeTab = "ftab";
    hub.objects = new Map<string, unknown>([
        ["window:w-main", { workspaceid: "mws" }],
        ["workspace:mws", { oid: "mws", activetabid: "mtab" }],
        ["tab:ftab", { blockids: ["b1"] }],
    ]);
    hub.reloads = [];
    hub.redocks = [];
    hub.redockFails = false;
    hub.answer = undefined;
    hub.focused = [];
    hub.closed = [];
    hub.emptiesTab = false;
    hub.backendTab = undefined;
    hub.guardAt = [];
    hub.guard = redockInProgress;
    setLabel("floating-1");
});
afterEach(() => {
    cleanup();
    setLabel("main");
});

describe("pickRedockTarget", () => {
    it("prefers the main window", () => {
        expect(pickRedockTarget([{ label: "window-a", windowId: "wa" }, { label: "main", windowId: "wm" }])).toEqual({ label: "main", windowId: "wm" });
    });
    it("falls back to another full window when main is gone", () => {
        expect(pickRedockTarget([{ label: "floating-1", windowId: "wf" }, { label: "window-a", windowId: "wa" }])).toEqual({ label: "window-a", windowId: "wa" });
    });
    it("never picks a floater, a browser-pane window, or a window that has no backend id yet", () => {
        expect(
            pickRedockTarget([
                { label: "floating-1", windowId: "wf" },
                { label: "browser-pane-x", windowId: "wb" },
                { label: "window-pool-1", windowId: null },
            ])
        ).toBeNull();
        expect(pickRedockTarget([])).toBeNull();
    });
    it("findRedockTarget is null when the host cannot list windows", async () => {
        hub.listFails = true;
        const err = vi.spyOn(console, "error").mockImplementation(() => {});
        expect(await findRedockTarget()).toBeNull();
        err.mockRestore();
    });
});

describe("redockFloaterInto", () => {
    it("redocks the floater's block into the target's active tab, reading the target on demand", async () => {
        expect(await redockFloaterInto({ label: "main", windowId: "w-main" })).toBe(true);
        expect(hub.reloads).toEqual(["window:w-main", "workspace:mws"]);
        expect(hub.redocks).toEqual([["b1", "ftab", "fws", "mtab", "mws"]]);
    });
    it("redocks every block of a floater that holds more than one", async () => {
        hub.objects.set("tab:ftab", { blockids: ["b1", "b2"] });
        expect(await redockFloaterInto({ label: "main", windowId: "w-main" })).toBe(true);
        expect(hub.redocks.map((a) => a[0])).toEqual(["b1", "b2"]);
    });
    it("does nothing when the target has no active tab, or cannot be read", async () => {
        hub.objects.set("workspace:mws", { oid: "mws", activetabid: "" });
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        expect(await redockFloaterInto({ label: "main", windowId: "w-main" })).toBe(false);
        warn.mockRestore();
        hub.objects.delete("window:w-main");
        const err = vi.spyOn(console, "error").mockImplementation(() => {});
        expect(await redockFloaterInto({ label: "main", windowId: "w-main" })).toBe(false);
        err.mockRestore();
        expect(hub.redocks).toEqual([]);
    });
    it("reports a failed saga as not redocked", async () => {
        hub.redockFails = true;
        const err = vi.spyOn(console, "error").mockImplementation(() => {});
        expect(await redockFloaterInto({ label: "main", windowId: "w-main" })).toBe(false);
        err.mockRestore();
    });
    it("needs the floater's own workspace and tab", async () => {
        hub.activeTab = undefined;
        expect(await redockFloaterInto({ label: "main", windowId: "w-main" })).toBe(false);
        expect(hub.redocks).toEqual([]);
    });
});

describe("redockThisFloater", () => {
    it("asks about unsaved text first, and docks and closes nothing when the person keeps it", async () => {
        hub.moveAllowed = false;
        hub.askedAbout.length = 0;
        expect(await redockThisFloater()).toBe(false);
        expect(hub.askedAbout).toEqual([["b1"]]);
        expect(hub.redocks).toHaveLength(0);
        expect(hub.closed).toHaveLength(0);
        expect(hub.focused).toHaveLength(0);
        hub.moveAllowed = true;
    });

    // The floater's own empty-tab watcher can be lost to an error in the update that empties the tab: the redock
    // closes the window itself once it has returned.
    it("closes the floater itself as soon as the redock has returned and its tab is empty", async () => {
        hub.emptiesTab = true;
        const log = vi.spyOn(console, "log").mockImplementation(() => {});
        expect(await redockThisFloater()).toBe(true);
        expect(hub.closed).toEqual(["floating-1"]);
        expect(redockInProgress()).toBe(false);
        log.mockRestore();
    });
    // The emptied tab comes on the event stream, the redock's reply on another connection: the reply can win.
    it("closes the floater at once when the redock returned before this window's copy of the tab emptied", async () => {
        hub.backendTab = { blockids: [] };
        const log = vi.spyOn(console, "log").mockImplementation(() => {});
        expect(await redockThisFloater()).toBe(true);
        expect(hub.reloads).toContain("tab:ftab");
        expect(hub.closed).toEqual(["floating-1"]);
        log.mockRestore();
    });
    it("leaves the floater when this window's copy of the tab is behind but the backend still holds a pane", async () => {
        hub.backendTab = { blockids: ["b2"] };
        const log = vi.spyOn(console, "log").mockImplementation(() => {});
        expect(await redockThisFloater()).toBe(true);
        expect(hub.closed).toEqual([]);
        log.mockRestore();
    });
    it("leaves the floater when the tab cannot be read back", async () => {
        hub.backendTab = "throw";
        const err = vi.spyOn(console, "error").mockImplementation(() => {});
        expect(await redockThisFloater()).toBe(true);
        expect(hub.closed).toEqual([]);
        err.mockRestore();
    });
    it("leaves the floater when a pane is still in it, and when the redock failed", async () => {
        expect(await redockThisFloater()).toBe(true);
        expect(hub.closed).toEqual([]);
        hub.redockFails = true;
        hub.emptiesTab = true;
        const err = vi.spyOn(console, "error").mockImplementation(() => {});
        expect(await redockThisFloater()).toBe(false);
        err.mockRestore();
        expect(hub.closed).toEqual([]);
    });
    it("redocks, then brings the target window forward", async () => {
        expect(await redockThisFloater()).toBe(true);
        expect(hub.redocks).toHaveLength(1);
        expect(hub.focused).toEqual(["main"]);
    });
    it("asks srv to go back to where the pane was torn from, with the main window's active tab as the fallback", async () => {
        expect(await redockThisFloater()).toBe(true);
        expect(hub.redocks).toEqual([["b1", "ftab", "fws", "mtab", "mws", null, null, false, ["b1"], "b1", true]]);
    });
    it("brings forward the window that shows where the pane went, not always the main one", async () => {
        hub.instances = [
            { label: "main", windowId: "w-main" },
            { label: "window-2", windowId: "w-2" },
            { label: "floating-1", windowId: "w-f" },
        ];
        hub.objects.set("window:w-2", { workspaceid: "ows" });
        hub.answer = { redocked: true, placed: "neighbour", target_workspace_id: "ows" };
        expect(await redockThisFloater()).toBe(true);
        expect(hub.focused).toEqual(["window-2"]);
    });
    it("brings the main window forward when no origin was found", async () => {
        hub.answer = { redocked: true, placed: "fallback", target_workspace_id: "mws" };
        expect(await redockThisFloater()).toBe(true);
        expect(hub.focused).toEqual(["main"]);
    });
    it("holds the redock guard across the saga AND the focus call, and releases it after", async () => {
        // The floater closes itself when its tab empties, which the backend broadcasts before the
        // saga call returns; the guard defers that close, or the focus call would never run.
        hub.objects.set("tab:ftab", { blockids: ["b1", "b2"] });
        expect(redockInProgress()).toBe(false);
        expect(await redockThisFloater()).toBe(true);
        expect(hub.guardAt).toEqual(["saga:true", "saga:true", "focus:true"]);
        expect(redockInProgress()).toBe(false);
    });
    it("releases the guard when the redock fails", async () => {
        hub.redockFails = true;
        const err = vi.spyOn(console, "error").mockImplementation(() => {});
        await redockThisFloater();
        err.mockRestore();
        expect(redockInProgress()).toBe(false);
    });
    it("does nothing in a window that is not a floater", async () => {
        setLabel("main");
        expect(await redockThisFloater()).toBe(false);
        expect(hub.redocks).toEqual([]);
    });
    it("does nothing, and moves no window, when there is nowhere to dock", async () => {
        hub.instances = [{ label: "floating-1", windowId: "w-f" }];
        expect(await redockThisFloater()).toBe(false);
        expect(hub.focused).toEqual([]);
    });
    it("does not bring a window forward when the redock failed", async () => {
        hub.redockFails = true;
        const err = vi.spyOn(console, "error").mockImplementation(() => {});
        expect(await redockThisFloater()).toBe(false);
        err.mockRestore();
        expect(hub.focused).toEqual([]);
    });
});

describe("FloatingRedockButton", () => {
    it("shows a Redock button with the tile glyph when a window can take the pane", async () => {
        const { container } = render(() => <FloatingRedockButton />);
        await waitFor(() => expect(container.querySelector("button")).not.toBeNull());
        const btn = container.querySelector("button")!;
        expect(btn.getAttribute("title")).toBe("Redock");
        expect(btn.querySelector("svg.pane-restore-glyph")).not.toBeNull();
    });
    it("is hidden when there is no window to dock to", async () => {
        hub.instances = [{ label: "floating-1", windowId: "w-f" }];
        const { container } = render(() => <FloatingRedockButton />);
        await new Promise((r) => setTimeout(r, 20));
        expect(container.querySelector("button")).toBeNull();
    });
    it("clicking it redocks and brings the main window forward", async () => {
        const { container } = render(() => <FloatingRedockButton />);
        await waitFor(() => expect(container.querySelector("button")).not.toBeNull());
        fireEvent.mouseDown(container.querySelector("button")!);
        fireEvent.mouseUp(container.querySelector("button")!);
        fireEvent.click(container.querySelector("button")!);
        await waitFor(() => expect(hub.redocks).toHaveLength(1));
        await waitFor(() => expect(hub.focused).toEqual(["main"]));
    });
    it("hides itself when the click finds the target gone", async () => {
        const { container } = render(() => <FloatingRedockButton />);
        await waitFor(() => expect(container.querySelector("button")).not.toBeNull());
        hub.instances = [{ label: "floating-1", windowId: "w-f" }];
        fireEvent.mouseDown(container.querySelector("button")!);
        fireEvent.mouseUp(container.querySelector("button")!);
        fireEvent.click(container.querySelector("button")!);
        await waitFor(() => expect(container.querySelector("button")).toBeNull());
        expect(hub.redocks).toEqual([]);
    });
});
