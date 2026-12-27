// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const order: string[] = [];
let blockMeta: Record<string, unknown> | undefined;
// Whether this window has the block yet: when not, only a reload gives it.
let blockCached = true;
const reload = vi.fn(async (id: string) => {
    order.push(`reload:${id}`);
    return { meta: blockMeta };
});
const pushNotification = vi.fn();
const removeNotificationById = vi.fn();
vi.mock("@/app/store/global", () => ({
    pushNotification: (...a: unknown[]) => pushNotification(...a),
    removeNotificationById: (...a: unknown[]) => removeNotificationById(...a),
    workspace: () => ({ oid: "ws-1" }),
    atoms: { activeTabId: () => "active" },
    MOS: {
        makeORef: (_t: string, id: string) => id,
        getObjectValue: () => (blockCached ? { meta: blockMeta } : undefined),
        reloadMuxObject: (id: string) => reload(id),
    },
}));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn() }));
vi.mock("@/app/store/mps-events", () => ({ WpsEvent: { AgentsChanged: "agents:changed" } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
let openResult: () => Promise<unknown> = async () => ({ block_id: "b1" });
let runtimeRows: {
    agent_id: string;
    state: string;
    block_id?: string;
    desired: string;
    name: string;
    provider: string;
    icon: string;
}[] = [];
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentRuntimeListCommand: async () => runtimeRows,
        AgentOpenCommand: async (_c: unknown, p: { tab_id: string }) => {
            order.push(`rpc:${p.tab_id}`);
            return openResult();
        },
    },
}));
vi.mock("@/app/store/agent-open-note", () => ({
    noteOpenedByPerson: (id: string) => order.push(`note:${id}`),
}));
let revealResult: { ok: boolean; reason?: string; detail?: string } = { ok: true };
const reveal = vi.fn(async (blockId: string, _opts: unknown) => {
    order.push(`reveal:${blockId}`);
    return revealResult;
});
let tabs = new Set<string>();
vi.mock("@/app/util/reveal-block", () => ({
    revealBlock: (...a: [string, unknown]) => reveal(...a),
    loadObject: async (_t: string, id: string) => (tabs.has(id) ? { oid: id } : null),
}));

let paneResult: () => Promise<string> = async () => "pane-1";
const createBlock = vi.fn(async (_def: unknown) => {
    order.push("pane");
    return paneResult();
});
vi.mock("@/app/store/block-layout-actions", () => ({ createBlock: (def: unknown) => createBlock(def) }));

const createTab = vi.fn(async (_ws: string, _name: string, _activate: boolean, _pinned: boolean) => {
    order.push("createtab");
    return "new-tab";
});
const closeTab = vi.fn(async (_ws: string, tabId: string) => {
    order.push(`closetab:${tabId}`);
});
vi.mock("@/app/store/services", () => ({
    WorkspaceService: {
        CreateTab: (ws: string, name: string, activate: boolean, pinned: boolean) => createTab(ws, name, activate, pinned),
        CloseTab: (ws: string, tabId: string) => closeTab(ws, tabId),
    },
}));
vi.mock("@/app/store/tab-actions", () => ({
    setActiveTab: async (tabId: string) => {
        order.push(`tab:${tabId}`);
    },
}));
const deleteLayoutModel = vi.fn((tabId: string) => order.push(`dellayout:${tabId}`));
vi.mock("@/layout/index", () => ({ deleteLayoutModelForTab: (tabId: string) => deleteLayoutModel(tabId) }));

import { openAgentInActiveTab, openAgentInNewTab, sharedAgentRuntime, STARTING_NOTICE_AFTER_MS } from "./agent-runtime-live";

const row = (over: Partial<(typeof runtimeRows)[number]> = {}) => ({
    agent_id: "a1",
    state: "idle",
    desired: "running",
    name: "Ada",
    provider: "claude",
    icon: "",
    ...over,
});

describe("openAgentInActiveTab", () => {
    beforeEach(() => {
        order.length = 0;
        reveal.mockClear();
        pushNotification.mockClear();
        removeNotificationById.mockClear();
        tabs = new Set();
        blockMeta = undefined;
        blockCached = true;
        reload.mockClear();
        revealResult = { ok: true };
        runtimeRows = [];
        openResult = async () => ({ block_id: "b1" });
        paneResult = async () => "pane-1";
        createBlock.mockClear();
    });

    it("notes the open for the agent before it asks srv, since the pane can mount before the answer", async () => {
        await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
        expect(order).toEqual(["note:a1", "rpc:active"]);
    });

    it("still notes it, and says why, when srv refuses", async () => {
        openResult = async () => {
            throw new Error("open in another pane");
        };
        const why = await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
        expect(why).toBe("open in another pane");
        expect(order[0]).toBe("note:a1");
    });

    // A first launch can install the harness's CLI and outlast the RPC client's old 5 s default; the palette then
    // reported "EC-TIME: timeout (5000ms)" for an open that was still going (#49374). While it works, the person is
    // told it is starting; a fast open shows nothing, and the notice is taken back when the open answers.
    it("says it is starting when srv takes a while, and takes the notice back when the open answers", async () => {
        vi.useFakeTimers();
        try {
            let answer!: () => void;
            openResult = () => new Promise((resolve) => { answer = () => resolve({ block_id: "b1" }); });
            const opening = openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
            await vi.advanceTimersByTimeAsync(STARTING_NOTICE_AFTER_MS - 10);
            expect(pushNotification).not.toHaveBeenCalled();
            await vi.advanceTimersByTimeAsync(20);
            expect(pushNotification).toHaveBeenCalledWith(expect.objectContaining({
                id: "agent-starting:a1",
                title: "Ada",
                message: "Starting Ada…",
                type: "info",
                persistent: true,
            }));
            answer();
            expect(await opening).toBeUndefined();
            expect(removeNotificationById).toHaveBeenCalledWith("agent-starting:a1");
        } finally {
            vi.useRealTimers();
        }
    });

    describe("when srv holds the open for a shared folder", () => {
        const held = "SHARED_FOLDER: Ada (host) and Aria (container) share a folder";

        beforeEach(() => {
            openResult = async () => {
                throw new Error(held);
            };
        });

        it("asks the person in an agent pane that carries the agent, and says nothing went wrong", async () => {
            const why = await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
            expect(why).toBeUndefined();
            expect(createBlock).toHaveBeenCalledWith({ meta: { view: "agent", agentName: "Ada", "layout:agent": "a1" } });
            expect(pushNotification).not.toHaveBeenCalled();
        });

        it("says why when the pane can't be made", async () => {
            paneResult = async () => {
                throw new Error("no tab");
            };
            expect(await openAgentInActiveTab({ agent_id: "a1", name: "Ada" })).toBe("Ada (host) and Aria (container) share a folder");
        });

        it("makes no pane for any other refusal", async () => {
            openResult = async () => {
                throw new Error("AGENT_LIVE_ELSEWHERE: it runs in another AgentMux");
            };
            expect(await openAgentInActiveTab({ agent_id: "a1", name: "Ada" }), "the words, without srv's code").toBe("it runs in another AgentMux");
            expect(createBlock).not.toHaveBeenCalled();
        });
    });

    describe("a parked agent", () => {
        beforeEach(async () => {
            runtimeRows = [row({ block_id: "blk-1" })];
            blockMeta = { "agent:parked": true, "agent:parkedFromTab": "tab-old" };
            tabs = new Set(["tab-old"]);
            await sharedAgentRuntime().load();
        });

        it("whose tab still exists is put back in it and shown there, in a window with its pane focused", async () => {
            const why = await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
            expect(why).toBeUndefined();
            // The tab is read again after the attach, so the reveal sees the block the attach put in it.
            expect(order).toEqual(["note:a1", "rpc:tab-old", "reload:tab-old", "reveal:blk-1"]);
            expect(reveal).toHaveBeenCalledWith("blk-1", {
                tabId: "tab-old",
                source: "open",
                quiet: true,
                requireRaised: true,
            });
        });

        it("is found even when this window has not loaded its block yet", async () => {
            blockCached = false;
            await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
            expect(reload).toHaveBeenCalledWith("blk-1");
            expect(order).toEqual(["note:a1", "reload:blk-1", "rpc:tab-old", "reload:tab-old", "reveal:blk-1"]);
        });

        it("whose tab is gone with its workspace opens in the active tab, with no failure notice", async () => {
            tabs = new Set();
            const why = await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
            expect(why).toBeUndefined();
            expect(order).toEqual(["note:a1", "rpc:active"]);
            expect(reveal).not.toHaveBeenCalled();
        });

        it("that remembers no tab opens in the active tab", async () => {
            blockMeta = { "agent:parked": true };
            await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
            expect(order).toEqual(["note:a1", "rpc:active"]);
        });

        // The other window showed the pane but the host could not bring it to the front: a switch there has not
        // happened, so the caller says why instead of closing the panel as if it had.
        it("reopened in another window whose raise is refused says its window could not be brought to the front", async () => {
            revealResult = { ok: false, reason: "remote-failed", detail: "window-not-raised" };
            const why = await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
            expect(why).toBe("its window could not be brought to the front");
            expect(reveal).toHaveBeenCalledWith("blk-1", {
                tabId: "tab-old",
                source: "open",
                quiet: true,
                requireRaised: true,
            });
        });

        it("whose workspace cannot be shown says so, since the pane is back in it and the active tab can't take it", async () => {
            revealResult = { ok: false, reason: "remote-failed", detail: "workspace-closed" };
            const why = await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
            expect(why).toMatch(/could not be opened/);
            expect(order).toEqual(["note:a1", "rpc:tab-old", "reload:tab-old", "reveal:blk-1"]);
        });

        // The bug this guards: the pane came back (the attach worked) but the reveal was taken over by a
        // newer request, and the person was told the workspace could not be opened in a window. The newer
        // request is the one showing the pane, so the older one saying nothing is right.
        it("whose reveal a newer request took over reports no error: that request shows the pane", async () => {
            revealResult = { ok: false, reason: "superseded" };
            expect(await openAgentInActiveTab({ agent_id: "a1", name: "Ada" })).toBeUndefined();
        });

        // The attach worked, so the pane is back: a reveal that only ran out of time waiting for a slow window is not a
        // failure of the open. Open says one neutral, temporary notice, and no caller shows an error (the Swarm row's red
        // note, "Couldn't open" in the palette and the attention list). The pane shows when the window catches up.
        it("whose reveal ends with no pane for it in its tab yet succeeds, with one neutral notice", async () => {
            revealResult = { ok: false, reason: "unplaced" };
            expect(await openAgentInActiveTab({ agent_id: "a1", name: "Ada" })).toBeUndefined();
            expect(pushNotification).toHaveBeenCalledTimes(1);
            const note = pushNotification.mock.calls[0][0];
            expect(note.type).toBe("info");
            expect(note.icon).not.toContain("exclamation");
            expect(note.message).toBe("Ada is open, but its tab has no pane for it yet. Click it again to bring it to the front.");
            expect(note.expiration).toBeGreaterThan(Date.now());
            expect(note.expiration).toBeLessThanOrEqual(Date.now() + 10_000);
        });

        it("whose reveal a newer request took over says nothing at all", async () => {
            revealResult = { ok: false, reason: "superseded" };
            expect(await openAgentInActiveTab({ agent_id: "a1", name: "Ada" })).toBeUndefined();
            expect(pushNotification).not.toHaveBeenCalled();
        });

        // Every other failure is still said, but in the reveal's own words: never "the workspace could not
        // be opened in a window" unless that is what happened. Silent would leave Open doing nothing.
        it("whose reveal fails another way says why in the reveal's words, not the workspace's", async () => {
            for (const [reason, text] of [
                ["mismatch", "it did not come to the front"],
                ["not-found", "it is no longer open"],
                ["stuck", "it did not respond in time"],
            ] as const) {
                revealResult = { ok: false, reason };
                expect(await openAgentInActiveTab({ agent_id: "a1", name: "Ada" })).toBe(text);
            }
            expect(pushNotification).not.toHaveBeenCalled();
        });

        it("still says why when srv refuses to put it back", async () => {
            openResult = async () => {
                throw new Error("provider can't run here");
            };
            expect(await openAgentInActiveTab({ agent_id: "a1", name: "Ada" })).toBe("provider can't run here");
        });
    });

    it("an agent whose block is not parked goes the usual way: srv opens it in the active tab", async () => {
        runtimeRows = [row({ block_id: "blk-1" })];
        blockMeta = {};
        await sharedAgentRuntime().load();
        await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
        expect(reveal).not.toHaveBeenCalled();
        expect(order).toEqual(["note:a1", "rpc:active"]);
    });

    it("an agent with no block goes the usual way", async () => {
        runtimeRows = [row()];
        await sharedAgentRuntime().load();
        await openAgentInActiveTab({ agent_id: "a1", name: "Ada" });
        expect(reveal).not.toHaveBeenCalled();
        expect(order).toEqual(["note:a1", "rpc:active"]);
    });
});

describe("openAgentInNewTab", () => {
    beforeEach(() => {
        order.length = 0;
        createTab.mockClear();
        closeTab.mockClear();
        deleteLayoutModel.mockClear();
        runtimeRows = [];
        blockMeta = undefined;
        openResult = async () => ({ block_id: "b1" });
    });

    // #50143: srv reuses an existing pane for the open, so creating a tab first left it empty — one empty
    // tab per repeated Open from Move in. An agent with a pane takes the existing-pane path instead.
    it("creates no tab when the agent already has a pane, and opens that pane instead", async () => {
        runtimeRows = [row({ block_id: "blk-1" })];
        blockMeta = {};
        await sharedAgentRuntime().load();
        const why = await openAgentInNewTab({ agent_id: "a1", name: "Ada" });
        expect(why).toBeUndefined();
        expect(createTab).not.toHaveBeenCalled();
        expect(order).toEqual(["note:a1", "rpc:active"]);
    });

    it("closes the tab it made when the open fails, so no empty tab is left behind", async () => {
        runtimeRows = [row()];
        await sharedAgentRuntime().load();
        openResult = async () => {
            throw new Error("CLI_NOT_AVAILABLE");
        };
        const why = await openAgentInNewTab({ agent_id: "a1", name: "Ada" });
        expect(why).toBe("CLI_NOT_AVAILABLE");
        expect(closeTab).toHaveBeenCalledWith("ws-1", "new-tab");
        expect(deleteLayoutModel).toHaveBeenCalledWith("new-tab");
        expect(order).toEqual(["note:a1", "createtab", "tab:new-tab", "rpc:new-tab", "closetab:new-tab", "dellayout:new-tab"]);
    });

    it("opens in the new tab and keeps it when the open succeeds", async () => {
        runtimeRows = [row()];
        await sharedAgentRuntime().load();
        const why = await openAgentInNewTab({ agent_id: "a1", name: "Ada" });
        expect(why).toBeUndefined();
        expect(closeTab).not.toHaveBeenCalled();
        expect(order).toEqual(["note:a1", "createtab", "tab:new-tab", "rpc:new-tab"]);
    });
});
