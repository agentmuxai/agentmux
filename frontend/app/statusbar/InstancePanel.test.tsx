// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * InstancePanel — the window list is headed by the open workspace's name,
 * which double-click or F2 renames (SPEC_WORKSPACES_2026_10_23.md §5).
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { rename, closedList, listClosed, removeOpen, reopen, removeClosed, showContextMenu, srvSlots, placeSlots } = vi.hoisted(() => {
    const closedList: { current: any[] } = { current: [] };
    // srv's slot order (`session_slots`): what it was told before, with the new windows at the end
    const srvSlots: { current: string[] } = { current: [] };
    return {
        srvSlots,
        placeSlots: vi.fn(async (keys: string[]) => {
            for (const k of keys) if (!srvSlots.current.includes(k)) srvSlots.current = [...srvSlots.current, k];
            return srvSlots.current;
        }),
        rename: vi.fn(async (_id: string, _name: string) => {}),
        closedList,
        listClosed: vi.fn(async () => closedList.current),
        removeOpen: vi.fn(async (_w: { windowId: string | null; label: string }, onRemoving?: () => void, _onFailed?: () => void, _ask?: (q: { title: string; description: string; remove: () => Promise<void> }) => void) => {
            onRemoving?.();
        }),
        reopen: vi.fn(async (_ws: string) => {}),
        removeClosed: vi.fn(async (_ws: string) => {}),
        showContextMenu: vi.fn(),
    };
});

const [clientMeta, setClientMeta] = createSignal<Record<string, unknown>>({});
const [entries, setEntries] = createSignal<Array<{ label: string; windowId: string | null }>>([]);
/** window id -> workspace id, for the host's window objects. */
const windowWorkspaces: { current: Record<string, string> } = { current: {} };
const windowNames: { current: Record<string, string> } = { current: {} };
const getObject = (oref: string) => {
    const id = oref.startsWith("window:") ? oref.slice("window:".length) : null;
    if (!id || !windowWorkspaces.current[id]) return null;
    const name = windowNames.current[id];
    return { oid: id, workspaceid: windowWorkspaces.current[id], meta: name ? { "window:displayname": name } : {} };
};

// The version panel's extra details have their own tests (InstancePanelDetails.test.tsx).
vi.mock("./InstancePanelDetails", () => ({ AboutMore: () => null }));
vi.mock("@/store/global", () => ({
    atoms: {
        client: () => ({ otype: "client", oid: "c1", version: 1, windowids: [], meta: clientMeta() }),
        muxWindow: () => null,
    },
    getApi: () => ({
        getAboutModalDetails: () => ({ version: "0.59.40" }),
        getWindowLabel: async () => "main",
        getDoubleClickTime: async () => 500,
        listWindowInstances: async () => [],
        focusWindow: async () => {},
    }),
    isDev: () => false,
    openWindowEntriesAtom: () => entries(),
    openFloatingPaneEntriesAtom: () => [],
}));
vi.mock("./MaintenanceSection", () => ({ MaintenanceSection: () => null }));
vi.mock("@/util/host-caps", () => ({ hostHas: () => false }));
vi.mock("@/app/store/launcher-event-store", () => ({ reconcileKnownEntriesFromSnapshot: vi.fn() }));
vi.mock("@/util/launcher-events", () => ({ launcherEventsActive: () => true }));
vi.mock("@/app/element/anchored-popover", () => ({
    AnchoredPopover: (p: { children: unknown }) => <div data-testid="panel">{p.children as any}</div>,
}));
vi.mock("@/util/clipboard", () => ({ writeText: vi.fn() }));
vi.mock("@/store/mos", () => ({ getMuxObjectLoadingAtom: () => () => null, getObjectValue: (o: string) => getObject(o), getMuxObjectAtom: (o: string) => () => getObject(o), makeORef: (t: string, id: string) => `${t}:${id}` }));
vi.mock("@/app/store/mos", () => ({ getMuxObjectLoadingAtom: () => () => null, getObjectValue: (o: string) => getObject(o), getMuxObjectAtom: (o: string) => () => getObject(o), makeORef: (t: string, id: string) => `${t}:${id}` }));
vi.mock("@/store/services", () => ({
    ObjectService: { UpdateObjectMeta: vi.fn(async () => {}) },
    WorkspaceService: { RenameUserWorkspace: rename, Flush: vi.fn() },
    WindowService: { ListClosedWindows: listClosed, PlaceWindowSlots: placeSlots },
}));
vi.mock("@/app/store/services", () => ({
    ObjectService: { UpdateObjectMeta: vi.fn(async () => {}) },
    WorkspaceService: { RenameUserWorkspace: rename, Flush: vi.fn() },
    WindowService: { ListClosedWindows: listClosed, PlaceWindowSlots: placeSlots },
}));
vi.mock("@/app/window/window-close", () => ({
    requestRemoveWindow: removeOpen,
    reopenClosedWindow: reopen,
    requestRemoveClosedWindow: async (w: { workspaceid: string }) => removeClosed(w.workspaceid),
}));
vi.mock("@/app/element/ui/open-menu-at", async (original) => ({ ...(await original<typeof import("@/app/element/ui/open-menu-at")>()), openMenuAt: showContextMenu }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: vi.fn() }));
vi.mock("@/app/store/window-opacity-store", () => ({ liveWindowOpacity: () => null, setWindowOpacityFor: vi.fn() }));
vi.mock("@/app/store/window-appearance", () => ({ opacityFor: () => 1, openNewWindowFromHere: vi.fn() }));
vi.mock("@/app/store/config-signals", () => ({ settingsAtom: () => ({}) }));

import { pushNotification } from "@/app/store/flash-notifications";
import { MENU_ICON } from "@/app/util/menu-icons";
import { InstancePanel } from "./InstancePanel";

const heading = () => document.querySelector<HTMLElement>('[data-hover-tip^="The open workspace"]')!;

function renderPanel() {
    return render(() => <InstancePanel anchor={{ getBoundingClientRect: () => new DOMRect() } as any} onClose={() => {}} />);
}

beforeEach(() => {
    setClientMeta({ "workspace:current": "w1", "workspace:name": "Default Workspace" });
    setEntries([{ label: "main", windowId: "win1" }]);
    windowWorkspaces.current = {};
    windowNames.current = {};
    srvSlots.current = [];
    closedList.current = [];
});

const flush = () => new Promise((r) => setTimeout(r, 0));

const closedWindow = (ws: string, name: string, at: number) => ({
    workspaceid: ws,
    closed_at_ms: at,
    name,
    tabs: 1,
    panes: 2,
    agents: [],
    running: 0,
});

afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

describe("InstancePanel workspace heading", () => {
    it("names the open workspace and counts its windows", () => {
        renderPanel();
        expect(heading()).toHaveTextContent("Default Workspace — 1 window");
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        expect(heading()).toHaveTextContent("Default Workspace — 2 windows");
        expect(screen.queryByText(/This process/)).toBeNull();
    });

    it("follows a rename made anywhere", () => {
        renderPanel();
        setClientMeta({ "workspace:name": "Reviews" });
        expect(heading()).toHaveTextContent("Reviews — 1 window");
    });

    it("falls back to Default Workspace when srv hasn't named one", () => {
        setClientMeta({});
        renderPanel();
        expect(heading()).toHaveTextContent("Default Workspace — 1 window");
    });

    it("renames on double-click, committing with Enter", async () => {
        renderPanel();
        fireEvent.dblClick(heading());
        const input = screen.getByLabelText("Workspace name") as HTMLInputElement;
        expect(input.value).toBe("Default Workspace");
        fireEvent.input(input, { target: { value: "  Reviews " } });
        fireEvent.keyDown(input, { key: "Enter" });
        expect(rename).toHaveBeenCalledWith("", "Reviews");
        expect(screen.queryByLabelText("Workspace name")).toBeNull();
    });

    it("renames on F2, and Escape cancels", () => {
        renderPanel();
        fireEvent.keyDown(heading(), { key: "F2" });
        const input = screen.getByLabelText("Workspace name");
        fireEvent.input(input, { target: { value: "Something" } });
        fireEvent.keyDown(input, { key: "Escape" });
        expect(rename).not.toHaveBeenCalled();
        expect(heading()).toHaveTextContent("Default Workspace — 1 window");
    });

    it("keeps the name when the input is left blank or unchanged", () => {
        renderPanel();
        fireEvent.dblClick(heading());
        const input = screen.getByLabelText("Workspace name");
        fireEvent.input(input, { target: { value: "   " } });
        fireEvent.keyDown(input, { key: "Enter" });
        fireEvent.dblClick(heading());
        fireEvent.blur(screen.getByLabelText("Workspace name"));
        expect(rename).not.toHaveBeenCalled();
    });

    it("says so when a rename fails", async () => {
        rename.mockRejectedValueOnce(new Error("disk full"));
        renderPanel();
        fireEvent.dblClick(heading());
        const input = screen.getByLabelText("Workspace name");
        fireEvent.input(input, { target: { value: "Reviews" } });
        fireEvent.keyDown(input, { key: "Enter" });
        await waitFor(() =>
            expect(pushNotification).toHaveBeenCalledWith(
                expect.objectContaining({ title: "Couldn't rename the workspace", message: "disk full" })
            )
        );
    });
});

describe("InstancePanel closed windows", () => {
    const at = new Date(2026, 9, 23, 14, 2).getTime();
    // The panel labels `at` against the clock: pin it to the same day, or the
    // label reads "closed yesterday …" after midnight. Only Date is faked, so
    // `flush`'s setTimeout still runs.
    beforeEach(() => {
        vi.useFakeTimers({ toFake: ["Date"] });
        vi.setSystemTime(new Date(2026, 9, 23, 18, 0));
    });
    afterEach(() => {
        vi.useRealTimers();
    });

    it("lists a closed window greyed with just its name, and counts it", async () => {
        closedList.current = [closedWindow("ws-2", "Scratch", at)];
        renderPanel();
        await flush();
        const row = screen.getByText("Scratch").closest(".instance-panel-window-row")!;
        expect(row).toHaveClass("instance-panel-window-row-closed");
        expect(row).toHaveTextContent(/^◌Scratch$/);
        expect(row).not.toHaveTextContent("closed");
        // the time is in the tooltip, not the row
        expect(row).toHaveAttribute("data-hover-tip", expect.stringContaining("closed 14:02"));
        expect(heading()).toHaveTextContent("Default Workspace — 2 windows");
    });

    it("reads Wizzy · 4 agents running for a closed window, and just the name when none run", async () => {
        closedList.current = [
            { ...closedWindow("ws-2", "Wizzy", at), agents: ["A", "B", "C", "D"], running: 4 },
            { ...closedWindow("ws-3", "Old", at), agents: ["Korp"], running: 0 },
            { ...closedWindow("ws-4", "Solo", at), agents: ["Korp"], running: 1 },
        ];
        renderPanel();
        await flush();
        expect(screen.getByText("Wizzy · 4 agents running")).toBeInTheDocument();
        expect(screen.getByText("Solo · 1 agent running")).toBeInTheDocument();
        const old = screen.getByText("Old").closest(".instance-panel-window-row")!;
        expect(old).not.toHaveTextContent("running");
        expect(screen.queryByText(/keep running without a window/)).toBeNull();
    });

    it("reopens a closed window from its row or its Reopen button", async () => {
        closedList.current = [closedWindow("ws-2", "Scratch", at)];
        renderPanel();
        await flush();
        fireEvent.click(screen.getByText("Scratch"));
        expect(reopen).toHaveBeenCalledWith("ws-2");
        fireEvent.click(screen.getByRole("button", { name: "Reopen" }));
        expect(reopen).toHaveBeenCalledTimes(2);
        expect(screen.getByRole("button", { name: "Remove Scratch from workspace" })).toBeEnabled();
    });

    it("removes a closed window from its right-click menu, without reopening it", async () => {
        closedList.current = [closedWindow("ws-2", "Scratch", at)];
        renderPanel();
        await flush();
        fireEvent.contextMenu(screen.getByText("Scratch"));
        const items = showContextMenu.mock.calls[0][0] as { label: string; click: () => void }[];
        expect(items.map((i) => i.label)).toEqual(["Remove from workspace"]);
        expect((items[0] as { icon?: string }).icon).toBe(MENU_ICON.close);
        items[0].click();
        expect(removeClosed).toHaveBeenCalledWith("ws-2");
        expect(reopen).not.toHaveBeenCalled();
    });

    it("an open window's slot removes it from the workspace", async () => {
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        renderPanel();
        const slots = screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ });
        expect(slots).toHaveLength(2);
        fireEvent.click(slots[1]);
        expect(removeOpen).toHaveBeenCalledWith({ windowId: "win2", label: "window-2" }, expect.any(Function), expect.any(Function), expect.any(Function), expect.anything());
    });

    it("asks in the panel, not over the window, when an agent in the window is working", async () => {
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        const remove = vi.fn(async () => {});
        removeOpen.mockImplementationOnce(async (_w, _removing, _failed, ask) => {
            ask({ title: "Korp is working. Remove this window?", description: "This stops 1 agent.", remove });
        });
        const scrolled = vi.fn();
        Element.prototype.scrollIntoView = scrolled;
        renderPanel();
        fireEvent.click(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        await flush();
        // At a large chrome zoom the popover's own height would hide the buttons: the panel brings itself into view.
        expect(scrolled).toHaveBeenCalledWith({ block: "nearest" });
        const panel = screen.getByRole("group", { name: "Korp is working. Remove this window?" });
        expect(panel).toHaveTextContent("This stops 1 agent.");
        expect(document.querySelector('[role="dialog"][aria-modal="true"]')).toBeNull();
        expect(remove).not.toHaveBeenCalled();

        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(screen.queryByRole("group", { name: "Korp is working. Remove this window?" })).toBeNull();
        expect(remove).not.toHaveBeenCalled();

        removeOpen.mockImplementationOnce(async (_w, _removing, _failed, ask) => {
            ask({ title: "Korp is working. Remove this window?", description: "This stops 1 agent.", remove });
        });
        fireEvent.click(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        await flush();
        fireEvent.click(screen.getByRole("button", { name: "Remove window" }));
        await flush();
        expect(remove).toHaveBeenCalledTimes(1);
        expect(screen.queryByRole("group", { name: "Korp is working. Remove this window?" })).toBeNull();
    });

    it("the only open window's slot is disabled, closed windows or not", async () => {
        closedList.current = [closedWindow("ws-2", "Scratch", at)];
        renderPanel();
        await flush();
        const slot = screen.getByRole("button", { name: "The last window; use New Workspace to start over" });
        expect(slot).toBeDisabled();
        fireEvent.click(slot);
        expect(removeOpen).not.toHaveBeenCalled();
    });

    it("asks srv again when a window opens or closes", async () => {
        renderPanel();
        await flush();
        expect(listClosed).toHaveBeenCalledTimes(1);
        closedList.current = [closedWindow("ws-9", "Ops", at)];
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        await flush();
        expect(listClosed).toHaveBeenCalledTimes(2);
        expect(screen.getByText("Ops")).toBeInTheDocument();
    });
});

describe("InstancePanel window slots", () => {
    const names = () =>
        Array.from(document.querySelectorAll(".instance-panel-window-row .instance-panel-window-name")).map((n) => n.textContent);

    const twoOpen = () => {
        windowWorkspaces.current = { win1: "ws-1", win2: "ws-2", win3: "ws-3" };
        windowNames.current = { win1: "Alpha", win2: "Bravo", win3: "Charlie" };
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
            { label: "window-3", windowId: "win3" },
        ]);
    };

    it("a window keeps its slot when it closes: the row greys in place, not at the bottom", async () => {
        twoOpen();
        renderPanel();
        await flush();
        const before = names();
        expect(before).toHaveLength(3);
        // window-2 (the middle one) closes
        closedList.current = [{ ...closedWindow("ws-2", "Wizzy", 0), running: 3 }];
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-3", windowId: "win3" },
        ]);
        await flush();
        const after = names();
        expect(after).toHaveLength(3);
        expect(before).toEqual(["Alpha", "Bravo", "Charlie"]);
        expect(after).toEqual(["Alpha", "Wizzy · 3 agents running", "Charlie"]);
    });

    it("and goes back to the same slot when it reopens", async () => {
        twoOpen();
        renderPanel();
        await flush();
        const before = names();
        closedList.current = [closedWindow("ws-2", "Wizzy", 0)];
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-3", windowId: "win3" },
        ]);
        await flush();
        closedList.current = [];
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-3", windowId: "win3" },
            { label: "window-2", windowId: "win2" },
        ]);
        await flush();
        expect(names()).toEqual(before);
    });

    it("keeps the order across the panel being closed and opened again", async () => {
        twoOpen();
        const first = renderPanel();
        await flush();
        const before = names();
        first.unmount();
        // while it is closed the middle window closes
        closedList.current = [closedWindow("ws-2", "Wizzy", 0)];
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-3", windowId: "win3" },
        ]);
        renderPanel();
        await flush();
        expect(names()).toEqual(["Alpha", "Wizzy", "Charlie"]);
    });

    it("a window that is discarded leaves, and the rows after it move up", async () => {
        twoOpen();
        renderPanel();
        await flush();
        const before = names();
        // it is neither open nor closed any more, and srv has forgotten its slot
        srvSlots.current = srvSlots.current.filter((k) => k !== "ws-2");
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-3", windowId: "win3" },
        ]);
        await flush();
        expect(names()).toEqual([before[0], before[2]]);
    });

    it("a window deleted from this panel's own Remove leaves at once, with no row held for it", async () => {
        twoOpen();
        renderPanel();
        await flush();
        fireEvent.click(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        await flush();
        expect(removeOpen).toHaveBeenCalledTimes(1);
        // the host reports the window gone; srv has not yet been asked about the slots again
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-3", windowId: "win3" },
        ]);
        await flush();
        expect(names()).toEqual(["Alpha", "Charlie"]);
    });

    it("the trash of a row whose window id has not arrived (no opacity slider yet) still removes it: by its label, never ignored", async () => {
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: null },
        ]);
        renderPanel();
        await flush();
        fireEvent.click(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        expect(removeOpen).toHaveBeenCalledWith({ windowId: null, label: "window-2" }, expect.any(Function), expect.any(Function), expect.any(Function), expect.anything());
    });

    it("a window removed from this panel leaves the list at once, before the host has dropped it, and the count follows", async () => {
        twoOpen();
        renderPanel();
        await flush();
        expect(heading().textContent).toContain("3 windows");
        fireEvent.click(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        await flush();
        // the host still lists window-2 (it is being torn down), as it does for seconds, with its id already gone
        expect(names()).toEqual(["Alpha", "Charlie"]);
        expect(heading().textContent).toContain("2 windows");
    });

    it("the row is back if the close failed, and a label the host lists again after dropping it is shown again", async () => {
        twoOpen();
        renderPanel();
        await flush();
        removeOpen.mockImplementationOnce(async (_w, onRemoving, onFailed) => {
            onRemoving?.();
            onFailed?.(); // closeWindow refused
        });
        fireEvent.click(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        await flush();
        expect(names()).toEqual(["Alpha", "Bravo", "Charlie"]);
        // removed for real this time: the host drops it, then a new window takes the label
        fireEvent.click(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        await flush();
        expect(names()).toEqual(["Alpha", "Charlie"]);
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-3", windowId: "win3" },
        ]);
        await flush();
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
            { label: "window-3", windowId: "win3" },
        ]);
        await flush();
        expect(names()).toHaveLength(3);
    });

    it("a closed window does not move when another one closes after it", async () => {
        vi.useFakeTimers();
        try {
            windowWorkspaces.current = { win1: "ws-1" };
            closedList.current = [closedWindow("ws-9", "Ops", 0), closedWindow("ws-8", "Zed", 0)];
            renderPanel();
            await vi.advanceTimersByTimeAsync(10);
            expect(names()).toEqual(["Window 1", "Ops", "Zed"]);
            // srv lists the newest close first: Zed just closed, so it now leads its list
            closedList.current = [closedWindow("ws-8", "Zed", 5), closedWindow("ws-9", "Ops", 0)];
            await vi.advanceTimersByTimeAsync(2100);
            expect(names()).toEqual(["Window 1", "Ops", "Zed"]);
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("InstancePanel follows the order srv keeps", () => {
    const names = () =>
        Array.from(document.querySelectorAll(".instance-panel-window-row .instance-panel-window-name")).map((n) => n.textContent);

    it("lists the windows in srv's order, whatever order the host and the closed list give", async () => {
        windowWorkspaces.current = { win1: "ws-1", win2: "ws-2" };
        windowNames.current = { win1: "Alpha", win2: "Bravo" };
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        closedList.current = [closedWindow("ws-9", "Ops", 0)];
        // after a restart: the closed window was the first slot
        srvSlots.current = ["ws-9", "ws-1", "ws-2"];
        renderPanel();
        await flush();
        await flush();
        expect(names()).toEqual(["Ops", "Alpha", "Bravo"]);
    });

    it("tells srv which windows are shown, and a window it has no slot for goes at the end", async () => {
        windowWorkspaces.current = { win1: "ws-1", win2: "ws-2", win3: "ws-3" };
        windowNames.current = { win1: "Alpha", win2: "Bravo", win3: "Charlie" };
        srvSlots.current = ["ws-1", "ws-2"];
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        renderPanel();
        await flush();
        expect(placeSlots).toHaveBeenCalledWith(expect.arrayContaining(["ws-1", "ws-2"]));
        // a new window opens: it is the last row
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-3", windowId: "win3" },
            { label: "window-2", windowId: "win2" },
        ]);
        await flush();
        await flush();
        expect(srvSlots.current).toEqual(["ws-1", "ws-2", "ws-3"]);
        expect(names()).toHaveLength(3);
        expect(names()).toEqual(["Alpha", "Bravo", "Charlie"]);
    });

    it("two panels draw the same order after a close, a reopen, a new window and a reload of one of them", async () => {
        vi.useFakeTimers();
        const tick = (ms = 20) => vi.advanceTimersByTimeAsync(ms);
        try {
            const namesIn = (root: HTMLElement) =>
                Array.from(root.querySelectorAll(".instance-panel-window-row .instance-panel-window-name")).map((n) => n.textContent);
            windowWorkspaces.current = { win1: "ws-1", win2: "ws-2", win3: "ws-3", win4: "ws-4" };
            windowNames.current = { win1: "Alpha", win2: "Bravo", win3: "Charlie", win4: "Delta" };
            const open = (...ids: number[]) => setEntries(ids.map((n) => ({ label: n === 1 ? "main" : `window-${n}`, windowId: `win${n}` })));
            open(1, 2, 3);
            const one = renderPanel();
            const two = renderPanel();
            await tick();
            expect(namesIn(one.container)).toEqual(["Alpha", "Bravo", "Charlie"]);
            expect(namesIn(two.container)).toEqual(namesIn(one.container));

            // the middle window closes
            open(1, 3);
            closedList.current = [closedWindow("ws-2", "Bravo", 0)];
            await tick(700);
            expect(namesIn(one.container)).toEqual(["Alpha", "Bravo", "Charlie"]);
            expect(namesIn(two.container)).toEqual(namesIn(one.container));

            // one panel is reloaded (a window that loaded later): it must draw the same order
            two.unmount();
            const reloaded = renderPanel();
            await tick();
            expect(namesIn(reloaded.container)).toEqual(namesIn(one.container));

            // reopened, then a new window opens: it is last, in both
            closedList.current = [];
            open(1, 3, 2);
            await tick(700);
            open(1, 3, 2, 4);
            await tick(700);
            expect(namesIn(one.container)).toEqual(["Alpha", "Bravo", "Charlie", "Delta"]);
            expect(namesIn(reloaded.container)).toEqual(namesIn(one.container));
        } finally {
            vi.useRealTimers();
        }
    });

    it("never sends a stand-in key to srv", async () => {
        // the host lists the window before its object has loaded
        setEntries([{ label: "main", windowId: "win1" }]);
        renderPanel();
        await flush();
        for (const [keys] of placeSlots.mock.calls) {
            expect(keys.some((k: string) => k.startsWith("label:"))).toBe(false);
        }
    });
});

describe("InstancePanel slots while objects load", () => {
    const names = () =>
        Array.from(document.querySelectorAll(".instance-panel-window-row .instance-panel-window-name")).map((n) => n.textContent);

    it("a window listed before its object loaded keeps its place when the object arrives", async () => {
        // the host lists both windows; neither window object is cached yet
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        closedList.current = [closedWindow("ws-9", "Ops", 0)];
        srvSlots.current = ["ws-9"];
        const view = renderPanel();
        await flush();
        // srv has a slot for the closed one only: the windows it has not placed go after it
        expect(names()).toEqual(["Ops", "Window 1", "Window 2"]);
        // the objects load: the open windows are now known by their workspaces, and take the next slots
        windowWorkspaces.current = { win1: "ws-1", win2: "ws-2" };
        windowNames.current = { win1: "Alpha", win2: "Bravo" };
        // anything that makes the panel look again
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        await flush();
        expect(names()).toEqual(["Ops", "Alpha", "Bravo"]);
        view.unmount();
    });

    it("asks again once the request in flight settles when one is wanted meanwhile, and survives one that never settles", async () => {
        vi.useFakeTimers();
        try {
            let release: (v: any[]) => void = () => {};
            listClosed.mockImplementationOnce(() => new Promise((r) => (release = r)));
            renderPanel();
            await vi.advanceTimersByTimeAsync(10);
            expect(listClosed).toHaveBeenCalledTimes(1);
            // a reopen asks for a fresh list while the first request is still out
            closedList.current = [closedWindow("ws-2", "Wizzy", 0)];
            setEntries([
                { label: "main", windowId: "win1" },
                { label: "window-2", windowId: "win2" },
            ]);
            await vi.advanceTimersByTimeAsync(10);
            expect(listClosed).toHaveBeenCalledTimes(1);
            release([]);
            await vi.advanceTimersByTimeAsync(10);
            expect(listClosed).toHaveBeenCalledTimes(2);
            expect(screen.getByText("Wizzy")).toBeInTheDocument();
            // a request that never settles is dropped after its timeout and the next one goes out
            listClosed.mockImplementationOnce(() => new Promise(() => {}));
            await vi.advanceTimersByTimeAsync(2100);
            const stuck = listClosed.mock.calls.length;
            await vi.advanceTimersByTimeAsync(12_000);
            expect(listClosed.mock.calls.length).toBeGreaterThan(stuck);
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("InstancePanel stays current while open", () => {
    beforeEach(() => {
        vi.useFakeTimers();
    });
    afterEach(() => {
        vi.useRealTimers();
    });

    const rowNames = () =>
        Array.from(document.querySelectorAll(".instance-panel-window-row .instance-panel-window-name")).map((n) => n.textContent);

    const twoWindows = () => {
        windowWorkspaces.current = { win1: "ws-1", win2: "ws-2" };
        windowNames.current = { win1: "Alpha", win2: "Bravo" };
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
    };

    it("shows a close that srv records after the host reports it, with no reopening", async () => {
        twoWindows();
        renderPanel();
        await vi.advanceTimersByTimeAsync(10);
        // the host reports the close first; srv has no record of it yet
        setEntries([{ label: "main", windowId: "win1" }]);
        await vi.advanceTimersByTimeAsync(10);
        // the closed window's row stays where it was, greyed: it is not removed and added back
        expect(rowNames()).toEqual(["Alpha", "Bravo"]);
        expect(document.querySelectorAll(".instance-panel-window-row-closed")).toHaveLength(1);
        closedList.current = [closedWindow("ws-2", "Wizzy", 0)];
        await vi.advanceTimersByTimeAsync(700);
        expect(rowNames()).toEqual(["Alpha", "Wizzy"]);
        expect(screen.getByText("Wizzy")).toBeInTheDocument();
    });

    it("never has the closed window's row missing between the close and srv's record of it", async () => {
        twoWindows();
        renderPanel();
        await vi.advanceTimersByTimeAsync(10);
        const seen: string[][] = [];
        const watch = new MutationObserver(() => seen.push(rowNames() as string[]));
        watch.observe(document.body, { childList: true, subtree: true, characterData: true });
        setEntries([{ label: "main", windowId: "win1" }]);
        closedList.current = [closedWindow("ws-2", "Wizzy", 0)];
        await vi.advanceTimersByTimeAsync(3000);
        watch.disconnect();
        expect(seen.length).toBeGreaterThan(0);
        for (const names of seen) expect(names).toHaveLength(2);
        expect(rowNames()).toEqual(["Alpha", "Wizzy"]);
    });

    it("keeps a just-closed window's row in its slot while srv has not listed it, and does nothing when it is clicked", async () => {
        twoWindows();
        renderPanel();
        await vi.advanceTimersByTimeAsync(10);
        setEntries([{ label: "main", windowId: "win1" }]);
        await vi.advanceTimersByTimeAsync(2500);
        expect(rowNames()).toEqual(["Alpha", "Bravo"]);
        // nothing to reopen or remove yet, so the row offers neither
        expect(screen.queryByRole("button", { name: "Reopen" })).toBeNull();
        expect(document.querySelectorAll(".instance-panel-window-row-closed[role=button]")).toHaveLength(0);
        fireEvent.click(document.querySelector(".instance-panel-window-row-closed")!);
        await vi.advanceTimersByTimeAsync(10);
        expect(reopen).not.toHaveBeenCalled();
    });

    it("a Remove that does not go through (cancelled, or failed) leaves no mark: a later close is held", async () => {
        twoWindows();
        removeOpen.mockImplementationOnce(async () => {});
        renderPanel();
        await vi.advanceTimersByTimeAsync(10);
        fireEvent.click(screen.getAllByRole("button", { name: /^Remove .+ from workspace$/ })[1]);
        await vi.advanceTimersByTimeAsync(10);
        setEntries([{ label: "main", windowId: "win1" }]);
        await vi.advanceTimersByTimeAsync(10);
        expect(rowNames()).toEqual(["Alpha", "Bravo"]);
    });

    it("drops the row once, and it does not come back, when srv never lists the window (nothing in it was worth keeping)", async () => {
        twoWindows();
        renderPanel();
        await vi.advanceTimersByTimeAsync(10);
        setEntries([{ label: "main", windowId: "win1" }]);
        await vi.advanceTimersByTimeAsync(5000);
        expect(rowNames()).toEqual(["Alpha", "Bravo"]);
        await vi.advanceTimersByTimeAsync(6000);
        expect(rowNames()).toEqual(["Alpha"]);
        await vi.advanceTimersByTimeAsync(4000);
        expect(rowNames()).toEqual(["Alpha"]);
    });

    it("drops the held row at once when srv has deleted the window's slot", async () => {
        twoWindows();
        renderPanel();
        await vi.advanceTimersByTimeAsync(10);
        // deleted from another window's panel: srv forgets its slot, and the next sync follows it
        srvSlots.current = srvSlots.current.filter((k) => k !== "ws-2");
        setEntries([{ label: "main", windowId: "win1" }]);
        await vi.advanceTimersByTimeAsync(2500);
        expect(rowNames()).toEqual(["Alpha"]);
    });

    it("reopening goes back to the open row in the same slot, with no gap", async () => {
        twoWindows();
        renderPanel();
        await vi.advanceTimersByTimeAsync(10);
        setEntries([{ label: "main", windowId: "win1" }]);
        closedList.current = [closedWindow("ws-2", "Wizzy", 0)];
        await vi.advanceTimersByTimeAsync(700);
        expect(rowNames()).toEqual(["Alpha", "Wizzy"]);
        // reopened: srv no longer lists it as closed, the host lists it as open again
        closedList.current = [];
        setEntries([
            { label: "main", windowId: "win1" },
            { label: "window-2", windowId: "win2" },
        ]);
        await vi.advanceTimersByTimeAsync(700);
        expect(rowNames()).toEqual(["Alpha", "Bravo"]);
        expect(document.querySelectorAll(".instance-panel-window-row-closed")).toHaveLength(0);
    });

    it("follows a closed window's agents resuming or stopping", async () => {
        closedList.current = [{ ...closedWindow("ws-2", "Wizzy", 0), running: 4 }];
        renderPanel();
        await vi.advanceTimersByTimeAsync(10);
        expect(screen.getByText("Wizzy · 4 agents running")).toBeInTheDocument();
        closedList.current = [{ ...closedWindow("ws-2", "Wizzy", 0), running: 2 }];
        await vi.advanceTimersByTimeAsync(2100);
        expect(screen.getByText("Wizzy · 2 agents running")).toBeInTheDocument();
        closedList.current = [{ ...closedWindow("ws-2", "Wizzy", 0), running: 0 }];
        await vi.advanceTimersByTimeAsync(2100);
        expect(screen.getByText("Wizzy")).toBeInTheDocument();
    });

    it("does not rebuild a row that did not change, and stops asking when it closes", async () => {
        closedList.current = [closedWindow("ws-2", "Wizzy", 0)];
        const view = renderPanel();
        await vi.advanceTimersByTimeAsync(10);
        const row = screen.getByText("Wizzy").closest(".instance-panel-window-row");
        await vi.advanceTimersByTimeAsync(4100);
        expect(screen.getByText("Wizzy").closest(".instance-panel-window-row")).toBe(row);
        view.unmount();
        const calls = listClosed.mock.calls.length;
        await vi.advanceTimersByTimeAsync(10_000);
        expect(listClosed.mock.calls.length).toBe(calls);
    });
});

describe("InstancePanel rename fits the name's own cell", () => {
    const panelStyles = readFileSync(join(process.cwd(), "frontend/app/statusbar/_instance-panel.scss"), "utf8").replace(/\r\n/g, "\n");
    // jsdom has no layout, so what the browser lays out is pinned by the rule the input gets, and checked live
    // in a task dev build.
    const rule = (selector: string): string => {
        const at = panelStyles.indexOf(`${selector} {`);
        expect(at).toBeGreaterThanOrEqual(0);
        return panelStyles.slice(at, panelStyles.indexOf("}", at));
    };

    it("the window name input takes no width of its own, and has no border or padding that adds size", () => {
        const css = rule(".instance-panel-window-name-input");
        expect(css).toContain("flex: 1 1 0;");
        expect(css).toContain("width: 0;");
        expect(css).toContain("min-width: 0;");
        expect(css).toContain("box-sizing: border-box;");
        expect(css).toContain("padding: 0;");
        expect(css).toContain("margin: 0;");
        expect(css).toContain("border: 0;");
        expect(css).toContain("font: inherit;");
        expect(css).toContain("line-height: inherit;");
        expect(css).toContain("height: 1lh;");
        // the edit mark is an outline: it never changes the box
        expect(css).toContain("outline: 1px solid");
        expect(css).toContain("outline-offset: -1px;");
    });

    it("the workspace heading's input fills the heading and keeps the same box rules", () => {
        expect(rule(".instance-panel-workspace-name-input")).toContain("width: 100%;");
        expect(panelStyles).toContain(".instance-panel-window-name-input {");
    });

    it("both inputs ignore the default 20-character width, which a wider font would stretch", () => {
        setEntries([{ label: "main", windowId: "win1" }]);
        renderPanel();
        fireEvent.dblClick(heading());
        expect(screen.getByLabelText("Workspace name")).toHaveAttribute("size", "1");
        fireEvent.keyDown(screen.getByLabelText("Workspace name"), { key: "Escape" });
        fireEvent.dblClick(document.querySelector(".instance-panel-window-row")!);
        const input = document.querySelector(".instance-panel-window-row .instance-panel-window-name-input");
        expect(input).not.toBeNull();
        expect(input).toHaveAttribute("size", "1");
    });
});

describe("closedAtLabel", () => {
    it("says the time today, yesterday with the time, the date before", async () => {
        const { closedAtLabel } = await import("@/app/store/user-workspace");
        const now = new Date(2026, 9, 23, 18, 0);
        expect(closedAtLabel(new Date(2026, 9, 23, 14, 2).getTime(), now)).toBe("closed 14:02");
        expect(closedAtLabel(new Date(2026, 9, 22, 22, 10).getTime(), now)).toBe("closed yesterday 22:10");
        expect(closedAtLabel(new Date(2026, 9, 17, 9, 0).getTime(), now)).toMatch(/^closed \S+ 17$|^closed 17 \S+$/);
    });
});
