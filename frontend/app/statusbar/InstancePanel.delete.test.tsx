// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Deleting windows from the status bar panel: a trash on every line, and the panel stays open however
 * a line is deleted. The popover, the right-click menu and window-close.ts are the real ones.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// Hoisted: a module imported for real reads a window object while it loads.
const h = vi.hoisted(() => {
    const windowWorkspaces: Record<string, string> = {};
    return {
        calls: [] as string[],
        closed: [] as any[],
        agents: [] as { block_id: string; name: string; working: boolean }[],
        slots: [] as string[],
        unsaved: 0,
        getObject: (oref: string) => {
            const id = oref.startsWith("window:") ? oref.slice("window:".length) : null;
            return id && windowWorkspaces[id] ? { oid: id, workspaceid: windowWorkspaces[id], meta: {} } : null;
        },
    };
});

const [entries, setEntries] = createSignal<Array<{ label: string; windowId: string | null }>>([]);
const [floating, setFloating] = createSignal<Array<{ label: string; windowId: string | null }>>([]);

vi.mock("./InstancePanelDetails", () => ({ AboutMore: () => null }));
vi.mock("@/store/global", () => ({
    atoms: {
        client: () => ({ otype: "client", oid: "c1", version: 1, windowids: [], meta: { "workspace:name": "Default Workspace" } }),
        muxWindow: () => ({ oid: "win1" }),
    },
    getApi: () => ({
        getAboutModalDetails: () => ({ version: "0.59.40" }),
        getWindowLabel: async () => "main",
        getDoubleClickTime: async () => 500,
        listWindowInstances: async () => [],
        focusWindow: async () => {},
        closeWindow: async (label?: string) => void h.calls.push(`close:${label}`),
        closeWindowByLabel: async (label: string) => void h.calls.push(`closeByLabel:${label}`),
        openRestoredWindow: async () => "window-3",
    }),
    isDev: () => false,
    openWindowEntriesAtom: () => entries(),
    openFloatingPaneEntriesAtom: () => floating(),
    pushNotification: vi.fn(),
}));
vi.mock("./MaintenanceSection", () => ({ MaintenanceSection: () => null }));
vi.mock("@/util/host-caps", () => ({ hostHas: () => false }));
vi.mock("@/app/store/launcher-event-store", () => ({ reconcileKnownEntriesFromSnapshot: vi.fn() }));
vi.mock("@/util/launcher-events", () => ({ launcherEventsActive: () => true }));
vi.mock("@/util/clipboard", () => ({ writeText: vi.fn() }));
vi.mock("@/store/mos", () => ({ getMuxObjectLoadingAtom: () => () => null, getObjectValue: (o: string) => h.getObject(o), getMuxObjectAtom: (o: string) => () => h.getObject(o), makeORef: (t: string, id: string) => `${t}:${id}` }));
vi.mock("@/app/store/mos", () => ({ getMuxObjectLoadingAtom: () => () => null, getObjectValue: (o: string) => h.getObject(o), getMuxObjectAtom: (o: string) => () => h.getObject(o), makeORef: (t: string, id: string) => `${t}:${id}` }));
const services = vi.hoisted(() => () => ({
    ObjectService: { UpdateObjectMeta: async () => {}, GetObject: async () => ({ meta: { "window:unsavedfiles": h.unsaved } }) },
    WorkspaceService: { RenameUserWorkspace: async () => {}, Flush: () => {} },
    WindowService: {
        ListClosedWindows: async () => h.closed,
        PlaceWindowSlots: async (keys: string[]) => {
            for (const k of keys) if (!h.slots.includes(k)) h.slots = [...h.slots, k];
            return h.slots;
        },
        WindowAgents: async () => h.agents,
        DiscardWorkspaceOnClose: async (id: string) => void h.calls.push(`discard:${id}`),
        TakeClosedWindow: async (ws: string) => {
            h.calls.push(`take:${ws}`);
            return { workspaceid: ws };
        },
        DeleteClosedWindow: async (ws: string) => {
            h.calls.push(`delete:${ws}`);
            h.closed = h.closed.filter((w) => w.workspaceid !== ws);
        },
    },
}));
vi.mock("@/store/services", () => services());
vi.mock("@/app/store/services", () => services());
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: vi.fn() }));
vi.mock("@/app/store/window-opacity-store", () => ({ liveWindowOpacity: () => null, setWindowOpacityFor: vi.fn() }));
vi.mock("@/app/store/window-appearance", () => ({ opacityFor: () => 1, openNewWindowFromHere: vi.fn() }));
vi.mock("@/app/store/config-signals", () => ({ settingsAtom: () => ({}) }));
vi.mock("@/store/config-signals", () => ({ settingsAtom: () => ({}) }));
vi.mock("@/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/store/rpc-util", () => ({ TabRpcClient: {} }));

import { InstancePanel } from "./InstancePanel";

const onClose = vi.fn();
const flush = () => new Promise((r) => setTimeout(r, 0));
const closedWindow = (ws: string, name: string, running = 0) => ({
    workspaceid: ws,
    closed_at_ms: 1,
    name,
    tabs: 1,
    panes: 2,
    agents: [],
    running,
});

/** A press and its click, as a mouse does it: the popover dismisses on the press. */
async function press(el: Element) {
    fireEvent.mouseDown(el);
    fireEvent.click(el);
    await flush();
}
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const row = (name: string) => screen.getByText(name).closest(".instance-panel-window-row") as HTMLElement;

async function renderPanel() {
    render(() => <InstancePanel anchor={{ getBoundingClientRect: () => new DOMRect() } as any} onClose={onClose} />);
    await flush();
    await flush();
}

beforeEach(() => {
    Element.prototype.scrollIntoView = () => {};
    h.calls = [];
    h.closed = [];
    h.agents = [];
    h.slots = [];
    h.unsaved = 0;
    setEntries([{ label: "main", windowId: "win1" }]);
    setFloating([]);
});

afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

describe("a trash on every window line", () => {
    // The panel is anchored at the bottom: when a line goes, the one above slides under the pointer.
    describe("a second click at the same spot, before the lines have settled", () => {
        let now = 1_000_000;
        beforeEach(() => {
            now += 1_000_000;
            vi.spyOn(Date, "now").mockImplementation(() => now);
            setEntries([1, 2, 3, 4].map((n) => ({ label: n === 1 ? "main" : `window-${n}`, windowId: `win${n}` })));
        });
        afterEach(() => vi.restoreAllMocks());

        /** A real mouse click: it says where it was, and that it was a click. */
        async function pressAt(el: Element, clientX: number, clientY: number) {
            fireEvent.mouseDown(el);
            fireEvent.click(el, { detail: 1, clientX, clientY });
            await flush();
        }
        const trash = () => screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ });

        it("removes nothing: not the line that slid there, while another line or a later click still does", async () => {
            await renderPanel();
            await pressAt(trash()[3], 500, 300);
            expect(h.calls).toEqual(["discard:win4", "close:window-4"]);
            now += 300;
            await pressAt(trash()[2], 502, 301);
            expect(h.calls).toHaveLength(2);
            // Moving to another line is a choice, however soon.
            await pressAt(trash()[1], 500, 270);
            expect(h.calls).toContain("discard:win2");
            // So is the same spot once the lines have settled.
            now += 1000;
            await pressAt(trash()[1], 500, 270);
            expect(h.calls).toContain("discard:win3");
        });

        it("counts the button of the question too, since its panel going moves the lines", async () => {
            h.unsaved = 1;
            await renderPanel();
            await pressAt(trash()[3], 500, 300);
            h.unsaved = 0;
            await pressAt(button("Remove window"), 450, 400);
            expect(h.calls).toEqual(["discard:win4", "close:window-4"]);
            await pressAt(trash()[2], 450, 400);
            expect(h.calls).toHaveLength(2);
        });
    });

    it("puts a closed window's reopen directly left of its trash, the line's last control", async () => {
        h.closed = [closedWindow("ws-2", "Scratch")];
        await renderPanel();
        const controls = [...row("Scratch").querySelectorAll("button")].map((b) => b.getAttribute("aria-label"));
        expect(controls).toEqual(["Reopen", "Remove Scratch from workspace"]);
    });

    it("deletes a closed window from its trash without ever opening it, and the panel stays", async () => {
        h.closed = [closedWindow("ws-2", "Scratch"), closedWindow("ws-3", "Old")];
        await renderPanel();
        await press(button("Remove Scratch from workspace"));
        fireEvent.keyDown(button("Remove Old from workspace"), { key: "Enter" });
        await press(button("Remove Old from workspace"));
        expect(h.calls).toEqual(["delete:ws-2", "delete:ws-3"]);
        expect(onClose).not.toHaveBeenCalled();
    });

    it("asks first when a closed window has running agents, saying they keep running", async () => {
        h.closed = [closedWindow("ws-2", "Wizzy", 2)];
        await renderPanel();
        await press(button("Remove Wizzy · 2 agents running from workspace"));
        const panel = screen.getByRole("group", { name: "Remove this closed window from Default Workspace?" });
        expect(panel).toHaveTextContent("Its 2 running agents keep running and stay in My Agents.");
        expect(h.calls).toEqual([]);
        await press(button("Cancel"));
        expect(h.calls).toEqual([]);
        await press(button("Remove Wizzy · 2 agents running from workspace"));
        await press(button("Remove window"));
        expect(h.calls).toEqual(["delete:ws-2"]);
        expect(onClose).not.toHaveBeenCalled();
    });

    it("keeps the panel open when an open window is deleted", async () => {
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        await renderPanel();
        await press(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        expect(h.calls).toEqual(["discard:win2", "close:window-2"]);
        expect(onClose).not.toHaveBeenCalled();
    });

    it("closes a floating pane from its line, by its label, and the panel stays", async () => {
        setFloating([{ label: "floating-1", windowId: "winF" }]);
        await renderPanel();
        await press(button(/^Close .+/));
        expect(h.calls).toEqual(["discard:winF", "closeByLabel:floating-1"]);
        // Its line goes at once: the host still lists the pane while it tears it down.
        expect(screen.queryByRole("button", { name: /^Close .+/ })).toBeNull();
        expect(onClose).not.toHaveBeenCalled();
    });

    it("offers to remove a pane, not a window, for a floating pane that holds unsaved text", async () => {
        h.unsaved = 1;
        setFloating([{ label: "floating-1", windowId: "winF" }]);
        await renderPanel();
        await press(button(/^Close .+/));
        expect(screen.queryByRole("button", { name: "Remove window" })).toBeNull();
        await press(button("Remove pane"));
        expect(h.calls).toEqual(["discard:winF", "closeByLabel:floating-1"]);
    });

    it("asks in the panel before removing another window that holds unsaved text", async () => {
        h.unsaved = 2;
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        await renderPanel();
        await press(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        const title = /^.+ has 2 unsaved files\. Remove it from Default Workspace\?$/;
        expect(screen.getByRole("group", { name: title })).toHaveTextContent("The unsaved text is lost.");
        expect(h.calls).toEqual([]);
        await press(button("Remove window"));
        expect(h.calls).toEqual(["discard:win2", "close:window-2"]);
        expect(onClose).not.toHaveBeenCalled();
    });

    it("keeps the panel open when a closed window is removed from its right-click menu", async () => {
        h.closed = [closedWindow("ws-2", "Scratch")];
        await renderPanel();
        fireEvent.contextMenu(row("Scratch"));
        await press(await screen.findByRole("menuitem", { name: /Remove from workspace/ }));
        expect(h.calls).toEqual(["delete:ws-2"]);
        expect(onClose).not.toHaveBeenCalled();
    });

    it("still closes on a press outside", async () => {
        await renderPanel();
        fireEvent.mouseDown(document.body);
        expect(onClose).toHaveBeenCalledTimes(1);
    });

    it("closes only the row's right-click menu on Escape, not the panel", async () => {
        h.closed = [closedWindow("ws-2", "Scratch")];
        await renderPanel();
        fireEvent.contextMenu(row("Scratch"));
        const menu = await screen.findByRole("menu");
        fireEvent.keyDown(menu, { key: "Escape" });
        await flush();
        expect(screen.queryByRole("menu")).toBeNull();
        expect(onClose).not.toHaveBeenCalled();
    });
});
