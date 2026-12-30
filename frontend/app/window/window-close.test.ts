// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Closing a window keeps it in the workspace (SPEC_WORKSPACES_2026_10_23.md
// §2, §5): the close warning shows only with working agents and says where
// the window goes; removing one from the workspace asks first only when an
// agent in it is working.

import { beforeEach, describe, expect, it, vi } from "vitest";
import type { WindowAgent } from "@/app/store/services";
import { registerUnsavedEditor, UnsavedQuestion } from "@/app/view/editor/editor-unsaved";

const h = vi.hoisted(() => ({
    windowRecord: (async () => ({ meta: {} })) as (oref: string) => Promise<unknown>,
    calls: [] as string[],
    agents: [] as WindowAgent[],
    settings: {} as Record<string, unknown>,
    modals: [] as { component: unknown; props: any }[],
    pushNotification: vi.fn(),
    discardFails: false,
    closeFails: false,
    openFails: false,
    open: [] as unknown[],
    windows: 2,
    floating: [] as { label: string; windowId: string | null }[],
    asks: [] as { oref: string; ask: number }[],
    keepsRunning: false,
    settles: [] as string[],
}));

vi.mock("@/app/store/services", () => ({
    ObjectService: {
        GetObject: (oref: string) => h.windowRecord(oref),
        UpdateObjectMeta: async (oref: string, meta: Record<string, unknown>) => {
            if ("window:closegoing" in meta) return void h.calls.push(`going:${oref}`);
            h.asks.push({ oref, ask: meta["window:closeask"] as number });
        },
    },
    WindowService: {
        WindowAgents: async (id: string) => {
            h.calls.push(`agents:${id}`);
            return h.agents;
        },
        DiscardWorkspaceOnClose: async (id: string) => {
            if (h.discardFails) throw new Error("the last window can't be removed from the workspace");
            h.calls.push(`discard:${id}`);
        },
        TakeClosedWindow: async (ws: string) => {
            h.calls.push(`take:${ws}`);
            return { workspaceid: ws, x: 10, y: 20 };
        },
        ReleaseClosedWindow: async (ws: string) => {
            h.calls.push(`release:${ws}`);
        },
        DeleteClosedWindow: async (ws: string) => {
            h.calls.push(`delete:${ws}`);
        },
    },
}));
vi.mock("@/app/store/user-workspace", () => ({ workspaceName: () => "Default Workspace" }));
// What the other window's record says it holds unsaved; each test sets `h.windowRecord`.
vi.mock("@/store/config-signals", () => ({ settingsAtom: () => h.settings }));
vi.mock("@/store/global", () => ({
    atoms: { client: () => null, muxWindow: () => ({ oid: "win-1" }) },
    openWindowEntriesAtom: () => Array.from({ length: h.windows }, (_, i) => ({ label: `w${i}`, windowId: `win-${i}` })),
    getApi: () => ({
        closeWindow: async (label?: string) => {
            h.calls.push(label ? `close:${label}` : "close");
            if (h.closeFails) throw new Error("the window would not close");
        },
        focusWindow: async (label: string) => void h.calls.push(`focus:${label}`),
        getAboutModalDetails: () => ({ keepsRunning: h.keepsRunning }),
        openRestoredWindow: async (w: { workspaceid: string }) => {
            h.calls.push(`open:${w.workspaceid}`);
            if (h.openFails) throw new Error("no window");
            return "window-3";
        },
    }),
    pushNotification: h.pushNotification,
    openFloatingPaneEntriesAtom: () => h.floating,
}));
vi.mock("@/store/rpc-api", () => ({
    RpcApi: {
        SetConfigCommand: async (_c: unknown, patch: Record<string, unknown>) => {
            h.calls.push(`config:${JSON.stringify(patch)}`);
        },
    },
}));
vi.mock("@/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/modalmodel", () => ({
    openModal: (component: unknown, props: any) => {
        h.modals.push({ component, props });
        return { close: () => {} };
    },
    modalsModel: { isModalOpen: (component: unknown) => h.open.includes(component) },
}));
// The panes' held messages: the close must not go on before this has answered.
vi.mock("@/app/view/agent/hooks/held-on-leaving", () => ({
    settleHeldForClose: async (keepsRunning: boolean) => {
        await new Promise((r) => setTimeout(r, 0));
        h.settles.push(`${keepsRunning ? "send" : "box"}:${h.calls.some((c) => c.startsWith("close")) ? "late" : "in time"}`);
        return async () => void h.settles.push("unbox");
    },
}));
vi.mock("./window-close-confirm", () => ({ WindowCloseConfirm: "WindowCloseConfirm" }));
vi.mock("@/app/store/mos", () => ({ makeORef: (type: string, id: string) => `${type}:${id}` }));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({ revealForQuestion: async (id: string) => void h.calls.push(`reveal:${id}`) }));

import {
    closeKeepsAgentsRunning,
    closeWarningText,
    namesLine,
    removeClosedWindow,
    removeWarningText,
    reopenClosedWindow,
    requestCloseWindow,
    requestRemoveWindow,
    warnsBeforeClosing,
} from "./window-close";

const agent = (name: string, working: boolean): WindowAgent => ({ block_id: `b-${name}`, name, working });
const tick = () => new Promise((r) => setTimeout(r, 0));
/** The caller's panel: records the question the way a modal's props are recorded, with `remove` as its confirm. */
const ask = (q: { title: string; description: string; remove: () => Promise<void> }) =>
    void h.modals.push({ component: "RemoveQuestion", props: { ...q, onConfirm: q.remove } });

beforeEach(() => {
    h.windowRecord = async () => ({ meta: { "window:unsavedfiles": 0 } });
    h.calls = [];
    h.agents = [];
    h.settings = {};
    h.modals = [];
    h.discardFails = false;
    h.closeFails = false;
    h.openFails = false;
    h.open = [];
    h.windows = 2;
    h.floating = [];
    h.asks = [];
    h.keepsRunning = false;
    h.settles = [];
    h.pushNotification.mockReset();
});

describe("the close warning", () => {
    // The warning is for a close that stops agents: the setting that keeps them running is off.
    beforeEach(() => {
        h.settings = { "agents:always_available": false };
    });

    it("shows only when an agent has a turn running", () => {
        expect(warnsBeforeClosing([], {})).toBe(false);
        expect(warnsBeforeClosing([agent("Korp", false)], {})).toBe(false);
        expect(warnsBeforeClosing([agent("Korp", true)], {})).toBe(true);
        expect(warnsBeforeClosing([agent("Korp", true)], null)).toBe(true);
    });

    it("can be turned off", () => {
        expect(warnsBeforeClosing([agent("Korp", true)], { "window:confirmcloseworking": false })).toBe(false);
    });

    it("says who is working, how many agents stop, and that the window stays in the workspace", () => {
        const t = closeWarningText([agent("Korp", true), agent("Loap", false), agent("AgentX", true)], "Default Workspace", false);
        expect(t.title).toBe("Korp and AgentX are working. Close this window?");
        expect(t.description).toContain(
            "This stops 3 agents. The window stays in Default Workspace, and you can reopen it from the version panel."
        );
        expect(t.description).toContain("task dev build stops with its pane");
        expect(t.description).not.toMatch(/layout/i);
        expect(closeWarningText([agent("Korp", true)], "W", false).title).toBe("Korp is working. Close this window?");
    });

    it("says the last window opens again at the next launch", () => {
        const t = closeWarningText([agent("Korp", true)], "Default Workspace", true);
        expect(t.description).toContain("This stops 1 agent. AgentMux closes; the window stays in Default Workspace and opens again at the next launch.");
        expect(t.description).not.toMatch(/layout/i);
    });

    it("never warns when the agents keep running without the window", async () => {
        expect(closeKeepsAgentsRunning({}, 2)).toBe(true);
        expect(closeKeepsAgentsRunning(null, 2)).toBe(true);
        expect(closeKeepsAgentsRunning({ "agents:always_available": false }, 2)).toBe(false);
        expect(closeKeepsAgentsRunning({}, 1)).toBe(false);
        h.agents = [agent("Korp", true)];
        h.settings = {};
        await requestCloseWindow();
        expect(h.modals).toHaveLength(0);
        expect(h.calls).toEqual(["agents:win-1", "close"]);
    });

    it("still asks when it is the last window, which quits", async () => {
        h.agents = [agent("Korp", true)];
        h.settings = {};
        h.windows = 1;
        await requestCloseWindow();
        expect(h.modals).toHaveLength(1);
    });

    it("closes at once with no working agent", async () => {
        h.agents = [agent("Korp", false)];
        await requestCloseWindow();
        expect(h.modals).toHaveLength(0);
        expect(h.calls).toEqual(["agents:win-1", "close"]);
    });

    it("asks first with a working agent, and closes only on confirm", async () => {
        h.agents = [agent("Korp", true)];
        await requestCloseWindow();
        expect(h.calls).toEqual(["agents:win-1"]);
        expect(h.modals).toHaveLength(1);
        expect(h.modals[0].component).toBe("WindowCloseConfirm");
        expect(h.modals[0].props.description).toContain("you can reopen it from the version panel");
        h.modals[0].props.onConfirm(false);
        await tick();
        expect(h.calls).toEqual(["agents:win-1", "close"]);
    });

    it("words it for the last window when it is the only one open", async () => {
        h.agents = [agent("Korp", true)];
        h.windows = 1;
        await requestCloseWindow();
        expect(h.modals[0].props.description).toContain("opens again at the next launch");
    });

    it("asks only once while a confirmation is open", async () => {
        h.agents = [agent("Korp", true)];
        h.open = ["WindowCloseConfirm"];
        await requestCloseWindow();
        await requestRemoveWindow({ windowId: "win-2", label: "window-2" }, undefined, undefined, ask);
        expect(h.modals).toHaveLength(0);
        expect(h.calls).toEqual([]);
    });

    it("Don't ask again turns the warning off", async () => {
        h.agents = [agent("Korp", true)];
        await requestCloseWindow();
        h.modals[0].props.onConfirm(true);
        await tick();
        expect(h.calls).toContain('config:{"window:confirmcloseworking":false}');
        expect(h.calls).toContain("close");
    });
});

describe("closing the last window while AgentMux stays running", () => {
    const floats = [[], [{ label: "floating-1", windowId: "winF" }]];
    beforeEach(() => {
        h.windows = 1;
        h.keepsRunning = true;
        h.agents = [agent("Korp", true)];
    });

    it.each(floats.map((f) => [f.length, f] as const))("asks nothing, its agents keep running (%i floating)", async (_n, floating) => {
        h.floating = floating;
        expect(closeKeepsAgentsRunning({}, 1, true)).toBe(true);
        await requestCloseWindow();
        expect(h.modals).toHaveLength(0);
        expect(h.calls).toEqual(["agents:win-1", "close"]);
    });

    it.each(floats.map((f) => [f.length, f] as const))("says AgentMux keeps running when its agents stop (%i floating)", async (_n, floating) => {
        h.floating = floating;
        h.settings = { "agents:always_available": false };
        expect(closeKeepsAgentsRunning(h.settings, 1, true)).toBe(false);
        await requestCloseWindow();
        expect(h.modals[0].props.description).toContain(
            "This stops 1 agent. AgentMux keeps running; the window stays in Default Workspace and comes back with the next window you open."
        );
        expect(h.modals[0].props.description).not.toContain("AgentMux closes");
    });

    it.each(floats.map((f) => [f.length, f] as const))("keeps its words when AgentMux ends with the window (%i floating)", async (_n, floating) => {
        h.floating = floating;
        h.keepsRunning = false;
        await requestCloseWindow();
        expect(h.modals[0].props.description).toContain("This stops 1 agent. AgentMux closes;");
    });
});

describe("removing a window that holds unsaved Editor text", () => {
    const other = { windowId: "win-2", label: "window-2" };
    const remove = () => requestRemoveWindow(other, undefined, undefined, ask, { name: "Window 2" });

    it("asks first, naming the window and how many files, and removes only on yes", async () => {
        h.windowRecord = async () => ({ meta: { "window:unsavedfiles": 2 } });
        await remove();
        expect(h.modals[0].props.title).toBe("Window 2 has 2 unsaved items. Remove it from Default Workspace?");
        expect(h.modals[0].props.description).toContain("The unsaved text is lost.");
        expect(h.calls).toEqual(["agents:win-2"]);
        await h.modals[0].props.onConfirm();
        expect(h.calls).toEqual(["agents:win-2", "discard:win-2", "close:window-2"]);
    });

    it("says what the agents do as well, when one is working", async () => {
        h.agents = [agent("Korp", true)];
        h.windowRecord = async () => ({ meta: { "window:unsavedfiles": 1 } });
        await remove();
        expect(h.modals[0].props.title).toBe("Window 2 has 1 unsaved item. Remove it from Default Workspace?");
        expect(h.modals[0].props.description).toContain("The unsaved text is lost.");
        expect(h.modals[0].props.description).toContain("keeps running");
    });

    it("asks too when the window never said, or its record can't be read", async () => {
        h.windowRecord = async () => ({ meta: {} });
        await remove();
        h.windowRecord = async () => {
            throw new Error("srv is not answering");
        };
        await remove();
        expect(h.modals.map((m) => m.props.title)).toEqual([
            "Couldn't check Window 2 for unsaved text. Remove it from Default Workspace?",
            "Couldn't check Window 2 for unsaved text. Remove it from Default Workspace?",
        ]);
        expect(h.calls).not.toContain("discard:win-2");
    });

    it("asks after about a second when no answer comes, never removing silently", async () => {
        vi.useFakeTimers();
        try {
            h.windowRecord = () => new Promise(() => {});
            const asked = remove();
            await vi.advanceTimersByTimeAsync(900);
            expect(h.modals).toHaveLength(0);
            await vi.advanceTimersByTimeAsync(200);
            await asked;
            expect(h.modals[0].props.title).toContain("Couldn't check Window 2");
            expect(h.calls).not.toContain("discard:win-2");
        } finally {
            vi.useRealTimers();
        }
    });

    it("asks for a floating pane the same way, and closes it its own way on yes", async () => {
        h.windowRecord = async () => ({ meta: { "window:unsavedfiles": 1 } });
        const close = async (label: string) => void h.calls.push(`closeByLabel:${label}`);
        await requestRemoveWindow({ windowId: "winF", label: "floating-1" }, undefined, undefined, ask, { name: "Pane 1", close, pane: true });
        expect(h.modals[0].props.confirmLabel).toBe("Remove pane");
        await h.modals[0].props.onConfirm();
        expect(h.calls).toEqual(["agents:winF", "discard:winF", "closeByLabel:floating-1"]);
    });

    it("calls a floating pane a pane when the question is about its agent too", async () => {
        h.agents = [agent("Korp", true)];
        const floating = () => requestRemoveWindow({ windowId: "winF", label: "floating-1" }, undefined, undefined, ask, { name: "Pane 1", pane: true });
        h.settings = { "agents:always_available": true };
        await floating();
        h.settings = { "agents:always_available": false };
        await floating();
        for (const m of h.modals) {
            expect(m.props.title).toBe("Korp is working. Remove Pane 1 from Default Workspace?");
            expect(m.props.confirmLabel).toBe("Remove pane");
            expect(m.props.description).not.toContain("window");
        }
        expect(h.modals[0].props.description).toContain("keeps running");
        expect(h.modals[1].props.description).toContain("This stops 1 agent");
    });

    it("does not read the record of this window: its own Editors are asked", async () => {
        let read = 0;
        h.windowRecord = async () => ({ meta: { "window:unsavedfiles": ++read } });
        await requestRemoveWindow({ windowId: "win-1", label: "main" }, undefined, undefined, ask);
        expect(read).toBe(0);
    });
});

describe("removing an open window from the workspace", () => {
    it("removes at once when no agent in it is working, closing that window", async () => {
        h.agents = [agent("Korp", false)];
        await requestRemoveWindow({ windowId: "win-2", label: "window-2" }, undefined, undefined, ask);
        expect(h.modals).toHaveLength(0);
        expect(h.calls).toEqual(["agents:win-2", "discard:win-2", "close:window-2"]);
    });

    it("asks before closing a window the host has not named the id of, which can't be checked", async () => {
        await requestRemoveWindow({ windowId: null, label: "window-2" }, undefined, undefined, ask, { name: "Window 2" });
        expect(h.modals[0].props.title).toContain("Couldn't check Window 2");
        expect(h.calls).toEqual([]);
        await h.modals[0].props.onConfirm();
        expect(h.calls).toEqual(["close:window-2"]);
    });

    it("tells the caller when the window then does not close, on every path (no agent working, an agent working, no id)", async () => {
        h.closeFails = true;
        const failed: string[] = [];
        h.agents = [agent("Korp", false)];
        await requestRemoveWindow({ windowId: "win-2", label: "window-2" }, undefined, () => failed.push("direct"), ask);
        // an agent is working: the answer comes from the confirm panel, after requestRemoveWindow has resolved
        h.agents = [agent("Korp", true)];
        h.settings = { "window:confirmcloseworking": false };
        await requestRemoveWindow({ windowId: "win-2", label: "window-2" }, undefined, () => failed.push("confirmed"), ask);
        expect(failed).toEqual(["direct"]);
        await h.modals[0].props.onConfirm();
        expect(failed).toEqual(["direct", "confirmed"]);
        await requestRemoveWindow({ windowId: null, label: "window-3" }, undefined, () => failed.push("no id"), ask);
        await h.modals[1].props.onConfirm();
        expect(failed).toEqual(["direct", "confirmed", "no id"]);
        expect(h.pushNotification).toHaveBeenCalled();
    });

    it("tells the caller once the contents are deleted, just before the window closes", async () => {
        h.agents = [agent("Korp", false)];
        await requestRemoveWindow({ windowId: "win-2", label: "window-2" }, () => h.calls.push("removing"), undefined, ask);
        expect(h.calls).toEqual(["agents:win-2", "discard:win-2", "removing", "close:window-2"]);
    });

    it("asks first when an agent in it is working, even with the close warning off", async () => {
        h.agents = [agent("Korp", true), agent("Loap", false)];
        h.settings = { "window:confirmcloseworking": false };
        await requestRemoveWindow({ windowId: "win-2", label: "window-2" }, undefined, undefined, ask);
        expect(h.calls).toEqual(["agents:win-2"]);
        expect(h.modals[0].component).toBe("RemoveQuestion");
        await h.modals[0].props.onConfirm();
        expect(h.calls).toEqual(["agents:win-2", "discard:win-2", "close:window-2"]);
    });

    it("names another window in the question, and says 'this window' only of the one it is asked in", async () => {
        h.agents = [agent("Korp", true)];
        await requestRemoveWindow({ windowId: "win-2", label: "window-2" }, undefined, undefined, ask, { name: "Window 2" });
        await requestRemoveWindow({ windowId: "win-1", label: "main" }, undefined, undefined, ask, { name: "Window 1" });
        expect(h.modals.map((m) => m.props.title)).toEqual([
            "Korp is working. Remove Window 2 from Default Workspace?",
            "Korp is working. Remove this window from Default Workspace?",
        ]);
    });

    it("names the workspace and says the agents stay", () => {
        const t = removeWarningText([agent("Korp", true), agent("Loap", false)], "Default Workspace");
        expect(t.title).toBe("Korp is working. Remove this window from Default Workspace?");
        expect(t.description).toContain("This stops 2 agents and deletes the window's tabs and panes.");
        expect(t.description).toContain("The agents stay in My Agents");
    });

    it("keeps the window open when srv refuses", async () => {
        h.discardFails = true;
        await requestRemoveWindow({ windowId: "win-1", label: "main" }, undefined, undefined, ask);
        expect(h.calls).toEqual(["agents:win-1"]);
        expect(h.pushNotification).toHaveBeenCalled();
    });
});

describe("closed windows", () => {
    it("reopen where they were", async () => {
        await reopenClosedWindow("ws-1");
        expect(h.calls).toEqual(["take:ws-1", "open:ws-1"]);
    });

    it("reopen once when the row is clicked again while the window is opening", async () => {
        await Promise.all([reopenClosedWindow("ws-1"), reopenClosedWindow("ws-1")]);
        expect(h.calls).toEqual(["take:ws-1", "open:ws-1"]);
    });

    it("can be taken again at once when the window could not be opened", async () => {
        h.openFails = true;
        await reopenClosedWindow("ws-1");
        expect(h.calls).toEqual(["take:ws-1", "open:ws-1", "release:ws-1"]);
        expect(h.pushNotification).toHaveBeenCalled();
    });

    it("are removed without reopening", async () => {
        await removeClosedWindow("ws-1");
        expect(h.calls).toEqual(["delete:ws-1"]);
    });
});

describe("namesLine", () => {
    it("lists a few names and counts the rest", () => {
        expect(namesLine(["A"])).toBe("A");
        expect(namesLine(["A", "B", "C"])).toBe("A, B and C");
        expect(namesLine(["A", "B", "C", "D", "E", "F"])).toBe("A, B, C, D and 2 more");
    });
});

describe("closing a window with unsaved Editor text", () => {
    async function asked(discard: boolean) {
        const question = new UnsavedQuestion();
        const stop = registerUnsavedEditor("ed-1", { names: () => ["notes.md"], question });
        const closing = requestCloseWindow();
        await vi.waitFor(() => expect(question.names()).toEqual(["notes.md"]));
        expect(h.calls).toEqual(["reveal:ed-1"]);
        question.answer(discard);
        await closing;
        stop();
    }

    it("stays open when the text is kept", async () => {
        await asked(false);
        expect(h.calls).not.toContain("close");
    });

    it("closes once the person says discard", async () => {
        await asked(true);
        expect(h.calls).toContain("close");
    });
});

describe("closing the last window while a floating pane holds unsaved Editor text", () => {
    /** The pane's record: `unsaved` files, and `answer` to whatever was last asked of it (none: silent). */
    function pane(unsaved: number, answer?: "asking" | "go" | "stay") {
        h.windows = 1;
        h.floating = [{ label: "float-1", windowId: "f1" }];
        const reply = { answer };
        h.windowRecord = async () => ({
            meta: {
                "window:unsavedfiles": unsaved,
                "window:closeanswer": reply.answer ? { ask: h.asks.at(-1)?.ask, answer: reply.answer } : undefined,
            },
        });
        return reply;
    }

    it("asks the pane, in front, and waits for the person", async () => {
        const reply = pane(1, "asking");
        const closing = requestCloseWindow();
        await vi.waitFor(() => expect(h.calls).toContain("focus:float-1"));
        expect(h.asks.map((a) => a.oref)).toEqual(["window:f1"]);
        expect(h.calls).not.toContain("close");
        reply.answer = "go";
        await closing;
        // Told it is going, so it forgets the discarded text, and only then closed.
        expect(h.calls.slice(-2)).toEqual(["going:window:f1", "close"]);
    });

    it("stays open when the text is kept", async () => {
        pane(1, "stay");
        await requestCloseWindow();
        expect(h.calls).not.toContain("close");
    });

    it("stays open, and says so, when the pane does not answer", async () => {
        vi.useFakeTimers();
        try {
            pane(1);
            const closing = requestCloseWindow();
            await vi.advanceTimersByTimeAsync(10_000);
            await closing;
            expect(h.calls).not.toContain("close");
            expect(h.pushNotification).toHaveBeenCalledOnce();
        } finally {
            vi.useRealTimers();
        }
    });

    it("asks again on a second close, so a pane that lost the question can't hold the window for good", async () => {
        const reply = pane(1, "asking");
        const first = requestCloseWindow();
        await vi.waitFor(() => expect(h.asks).toHaveLength(1));
        await new Promise((r) => setTimeout(r, 5));
        const second = requestCloseWindow();
        await vi.waitFor(() => expect(h.asks).toHaveLength(2));
        await first;
        expect(h.calls).not.toContain("close");
        reply.answer = "go";
        await second;
        expect(h.calls.filter((c) => c === "close")).toHaveLength(1);
    });

    it("closes when the pane was closed while it was asked", async () => {
        pane(1, "asking");
        const closing = requestCloseWindow();
        await vi.waitFor(() => expect(h.asks).toHaveLength(1));
        h.floating = [];
        await closing;
        expect(h.calls).toContain("close");
    });

    it("does not ask a pane with everything saved", async () => {
        pane(0);
        await requestCloseWindow();
        expect(h.asks).toEqual([]);
        expect(h.calls).toContain("close");
    });

    it("does not ask when AgentMux keeps running without its windows: the panes stay", async () => {
        pane(1, "stay");
        h.keepsRunning = true;
        await requestCloseWindow();
        expect(h.asks).toEqual([]);
        expect(h.calls).toContain("close");
    });

    it("does not ask when another window stays, and the panes with it", async () => {
        pane(1, "stay");
        h.windows = 2;
        await requestCloseWindow();
        expect(h.asks).toEqual([]);
        expect(h.calls).toContain("close");
    });
});

describe("messages a window's panes still hold", () => {
    it("are sent before a window closes whose agents keep running", async () => {
        await requestCloseWindow();
        expect(h.settles).toEqual(["send:in time"]);
        expect(h.calls).toContain("close");
    });

    it("go to the message box when the agents end with the window", async () => {
        h.windows = 1;
        await requestCloseWindow();
        expect(h.settles).toEqual(["box:in time"]);
    });

    it("are sent when the last window closes and AgentMux stays running", async () => {
        h.windows = 1;
        h.keepsRunning = true;
        await requestCloseWindow();
        expect(h.settles).toEqual(["send:in time"]);
    });

    it("are left alone until the close is confirmed", async () => {
        h.settings = { "agents:always_available": false };
        h.agents = [agent("Korp", true)];
        await requestCloseWindow();
        expect(h.settles).toEqual([]);
        h.modals[0].props.onConfirm(false);
        await tick();
        await tick();
        expect(h.settles).toEqual(["box:in time"]);
    });

    it("are given back to the pane's box when the window does not close", async () => {
        h.closeFails = true;
        await requestCloseWindow().catch(() => {});
        expect(h.settles).toEqual(["send:in time", "unbox"]);
    });
});
