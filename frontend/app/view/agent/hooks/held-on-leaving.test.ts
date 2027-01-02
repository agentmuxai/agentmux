// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/**
 * A message still "Queued" in a pane when the pane, its window or its page goes away: it reaches the agent once, or it
 * is back in the message box, never both. The pane's own queue and send path are real; the RPC calls are stand-ins.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot } from "solid-js";

const hub = vi.hoisted(() => ({
    agentInput: vi.fn(),
    drafts: new Map<string, string>(),
    draftFiles: new Map<string, unknown[]>(),
    settings: {} as Record<string, unknown>,
    restoreRefs: vi.fn(),
    copies: vi.fn(),
}));

vi.mock("../attachments/attachment-draft", async (original) => ({
    ...(await original<typeof import("../attachments/attachment-draft")>()),
    getAttachmentDraft: () => ({ restoreRefs: hub.restoreRefs }),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (_client: unknown, data: unknown) => hub.agentInput(data),
        AgentInputDraftCommand: async (_client: unknown, data: { agent_id: string; text?: string; add_files?: unknown[]; take_files?: boolean }) => {
            if (data.text !== undefined) hub.drafts.set(data.agent_id, data.text);
            let files = hub.draftFiles.get(data.agent_id) ?? [];
            if (data.add_files) hub.draftFiles.set(data.agent_id, (files = [...files, ...data.add_files]));
            if (data.take_files) hub.draftFiles.delete(data.agent_id);
            return { text: hub.drafts.get(data.agent_id) ?? null, files: data.add_files || data.take_files ? files : undefined };
        },
        AgentQueuedCopyCommand: async (_client: unknown, data: unknown) => void hub.copies(data),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/store/config-signals", async (original) => ({
    ...(await original<typeof import("@/store/config-signals")>()),
    settingsAtom: () => hub.settings,
}));

import { useAgentCommands } from "./useAgentCommands";
import { CONNECTION_LOST } from "@/app/store/connection-lost";
import { followSend } from "../offline/held-sends";
import { settleHeldForClose } from "./held-on-leaving";
import { restoreDraftOnMount } from "../components/composer-actions";
import { raiseFailure } from "../failure/failure-writer";
import { getComposerDraft, resetReloadPersistenceForTests, setComposerDraft } from "../reload-persistence";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { addEventListener, snapshot as paneSnapshot, __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";

const BLOCK_ID = "block-leaving";
let meta: Record<string, unknown> | undefined;

beforeEach(() => {
    hub.agentInput.mockReset().mockResolvedValue(undefined);
    hub.drafts.clear();
    hub.draftFiles.clear();
    hub.restoreRefs.mockReset().mockResolvedValue(undefined);
    hub.copies.mockReset();
    hub.settings = {};
    meta = { agentId: "agent-one" };
    sessionStorage.clear();
    resetReloadPersistenceForTests();
});
afterEach(() => {
    unregisterPane(BLOCK_ID);
    resetDocSlots();
    resetPaneStateSlots();
});

/** A pane whose agent is mid-turn. */
function workingPane(): AgentPaneModel {
    const model = registerPane(BLOCK_ID, { agentId: "agent-one" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
    return model;
}

/** The pane's hook, holding `texts` typed mid-turn. `gone` disposes it, as closing or moving the pane does. */
async function holding(...texts: string[]) {
    const model = workingPane();
    const { commands, gone } = createRoot((gone) => ({
        gone,
        commands: useAgentCommands({
            blockId: BLOCK_ID,
            model,
            block: () => (meta ? ({ oid: BLOCK_ID, meta } as any) : undefined),
            provider: () => undefined,
            documentNodes: () => [],
            log: () => {},
            setAuthUrl: () => {},
            canRetry: () => false,
            loginWaiting: () => false,
            setAuthNotice: () => {},
            notifyControllerHealthy: () => {},
            forceControllerRefresh: async () => false,
            beginRecoveryFlow: () => {},
            endRecoveryFlow: () => {},
            isCancelled: () => false,
            resetCancelled: () => {},
            isBackendTurnActive: () => false,
            isBackendTurnConfirmedIdle: () => false,
            backToPicker: async () => {},
        }),
    }));
    for (const text of texts) await commands.sendMessage(text, /* wasAlreadyWorking */ true, null, []);
    expect(commands.hasHeldMessages()).toBe(texts.length > 0);
    return { model, commands, gone };
}

const sent = () => hub.agentInput.mock.calls.map(([data]) => (data as { message: string }).message);
const boxOf = (agentId: string) => hub.drafts.get(agentId) ?? "";
const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("a pane that goes away while its agent keeps running", () => {
    it("sends what it holds, once each, oldest first", async () => {
        const { gone } = await holding("first", "second");
        const ids = (paneSnapshot(BLOCK_ID)?.pending ?? []).map((m) => m.id);

        gone();
        await settled();

        expect(sent()).toEqual(["first", "second"]);
        expect(hub.agentInput.mock.calls.map(([data]) => (data as { message_id: string }).message_id)).toEqual(ids);
        expect(boxOf("agent-one")).toBe("");
    });

    it("puts it back in the agent's message box when the send fails", async () => {
        hub.agentInput.mockRejectedValue(new Error("no controller for block"));
        const { gone } = await holding("first", "second");

        gone();
        await settled();

        expect(boxOf("agent-one")).toBe("first\n\nsecond");
        expect(sent()).toEqual(["first"]); // nothing overtakes the one that failed
    });

    it("sends nothing to a login that was refused meanwhile", async () => {
        const { model, gone } = await holding("first");
        raiseFailure(model, {
            source: "command",
            failure: { code: "auth", title: "Not logged in", detail: "" } as any,
            at: Date.now(),
            turnAttempted: true,
            system: true,
        });

        gone();
        await settled();

        expect(sent()).toEqual([]);
        expect(boxOf("agent-one")).toBe("first");
    });

    it("never sends to another agent the pane has since taken", async () => {
        const { gone } = await holding("for the first agent");
        meta = { agentId: "agent-two" };

        gone();
        await settled();

        expect(sent()).toEqual([]);
        expect(boxOf("agent-one")).toBe("for the first agent");
        expect(boxOf("agent-two")).toBe("");
    });
});

describe("a pane that goes away while the connection to srv closes under what it sends", () => {
    const lose = () => hub.agentInput.mockReset().mockRejectedValue(new Error(CONNECTION_LOST));
    const eventsOf = async (run: () => Promise<void>) => {
        const events: Array<{ type: string; id?: string }> = [];
        const stop = addEventListener((_block, e) => events.push(e as { type: string; id?: string }));
        await run();
        stop();
        return (id: string) => events.filter((e) => e.id === id).map((e) => e.type);
    };
    const ids = () => (paneSnapshot(BLOCK_ID)?.pending ?? []).map((m) => m.id);

    it("is unknown and not refused for the one that was cut off, so nothing sends it again by itself", async () => {
        const { gone } = await holding("first", "second");
        const [first, second] = ids();
        lose();
        const of = await eventsOf(async () => {
            gone();
            await settled();
        });
        expect(sent()).toEqual(["first"]);
        expect(of(first)).toContain("pending-expired");
        expect(of(first)).not.toContain("pending-rejected");
        expect(of(second)).toContain("pending-rejected");
        expect(boxOf("agent-one")).toBe("first\n\nsecond");
    });

    it("leaves the words with whoever follows the send", async () => {
        const { gone } = await holding("typed offline");
        followSend(ids()[0]);
        lose();
        gone();
        await settled();
        expect(boxOf("agent-one")).toBe("");
    });
});

describe("a pane rebuilt on the same block, with text half typed in its box", () => {
    it("shows the returned message after that text, which its box reads before the agent's", async () => {
        hub.agentInput.mockRejectedValue(new Error("no controller for block"));
        const { gone } = await holding("held");
        setComposerDraft(BLOCK_ID, "half typed");

        gone();
        await settled();

        expect(getComposerDraft(BLOCK_ID)).toBe("half typed\n\nheld");
    });
});

describe("a pane whose agent ends with it", () => {
    it("puts what it holds back in the agent's message box and sends nothing", async () => {
        hub.settings = { "agents:always_available": false };
        const { gone } = await holding("first", "second");

        gone();
        await settled();

        expect(sent()).toEqual([]);
        expect(boxOf("agent-one")).toBe("first\n\nsecond");
    });
});

const picture = [{ id: "b".repeat(64), name: "shot.png" }];

/** A composer opening on the agent, with something already in its box, and what goes into its tray. */
async function composerOpensOn(agentId: string, attached: { id: string; name: string }[] = []) {
    const textarea = document.body.appendChild(document.createElement("textarea"));
    textarea.value = "typed since";
    const tray = { refs: () => attached, restoreRefs: vi.fn(async (_refs: unknown[]) => {}) };
    restoreDraftOnMount({
        textarea: () => textarea,
        historyAgent: agentId,
        attachmentDraft: tray,
        hist: { pos: 0, draft: "" },
    } as any);
    await settled();
    textarea.remove();
    return tray.restoreRefs;
}

describe("the files of a message that goes to the agent's message box", () => {
    beforeEach(() => {
        hub.settings = { "agents:always_available": false };
    });

    it("go with it, and come into the tray of the composer that next opens on the agent, once", async () => {
        const { commands, gone } = await holding();
        await commands.sendMessage("see the picture", true, null, picture);

        gone();
        await settled();

        expect(boxOf("agent-one")).toBe("see the picture");
        expect((await composerOpensOn("agent-one")).mock.calls).toEqual([[picture]]);
        expect((await composerOpensOn("agent-one")).mock.calls).toEqual([]);
    });

    it("are not attached a second time by a tray that has them", async () => {
        hub.draftFiles.set("agent-one", [...picture]);
        expect((await composerOpensOn("agent-one", picture)).mock.calls).toEqual([[[]]]);
    });

    it("stay with the draft when the composer is gone before srv answers", async () => {
        hub.draftFiles.set("agent-one", [...picture]);
        const textarea = document.createElement("textarea"); // never in the page
        textarea.value = "typed since";
        const tray = { refs: () => [], restoreRefs: vi.fn() };
        restoreDraftOnMount({
            textarea: () => textarea,
            historyAgent: "agent-one",
            attachmentDraft: tray,
            hist: { pos: 0, draft: "" },
        } as any);
        await settled();

        expect(tray.restoreRefs).not.toHaveBeenCalled();
        expect(hub.draftFiles.get("agent-one")).toEqual(picture);
    });

    it("come back out of it when the window stays after all", async () => {
        const { commands, gone } = await holding();
        await commands.sendMessage("see the picture", true, null, picture);

        const putBack = await settleHeldForClose(false);
        expect(hub.draftFiles.get("agent-one")).toEqual(picture);
        await putBack();

        expect(hub.restoreRefs.mock.calls).toEqual([[picture]]);
        expect(hub.draftFiles.get("agent-one")).toBeUndefined();
        gone();
    });
});

describe("a window that closes", () => {
    it("has sent what its panes hold by the time it may close, and sends nothing again when they go", async () => {
        const { commands, gone } = await holding("before the close");

        await settleHeldForClose(true);

        expect(sent()).toEqual(["before the close"]);
        expect(commands.hasHeldMessages()).toBe(false);
        gone();
        await settled();
        expect(sent()).toEqual(["before the close"]);
        expect(boxOf("agent-one")).toBe("");
    });

    it("has put it in the message box by then when the agents stop with it", async () => {
        const { gone } = await holding("before the quit");

        await settleHeldForClose(false);

        expect(sent()).toEqual([]);
        expect(boxOf("agent-one")).toBe("before the quit");
        gone();
    });
});

describe("a page that reloads", () => {
    it("has the message back in the box afterwards, and has not sent it", async () => {
        await holding("still typing this");

        window.dispatchEvent(new Event("pagehide"));
        // The new page: its pane mounts on the same block.
        createRoot((gone) => {
            useAgentCommands({ blockId: BLOCK_ID, model: workingPane(), block: () => undefined, provider: () => undefined } as any);
            gone();
        });
        await settled();

        expect(getComposerDraft(BLOCK_ID)).toBe("still typing this");
        expect(sent()).toEqual([]);
    });
});

// srv's copy is what a quit puts in the box, as a quit closes the page without asking it.
describe("srv's copy of what a pane holds", () => {
    /** The texts srv has a copy of, after everything it was told. */
    function copied(): string[] {
        const held = new Map<string, string>();
        for (const [data] of hub.copies.mock.calls as Array<[{ message_id: string; message?: string }]>) {
            if (data.message === undefined) held.delete(data.message_id);
            else held.set(data.message_id, data.message);
        }
        return [...held.values()];
    }

    it("has what is queued, and stays when the page is closed without being asked", async () => {
        const { gone } = await holding("first", "second");
        window.dispatchEvent(new Event("pagehide"));

        expect(copied()).toEqual(["first", "second"]);
        // With the agent each was typed to, whose box it goes into if the pane has moved on by then.
        expect(hub.copies.mock.calls[0][0]).toMatchObject({ agent_id: "agent-one" });
        gone(); // the queue went with the page; the pane is not to reach the next test
    });

    it("drops what is taken back", async () => {
        const { commands, gone } = await holding("first", "second");
        commands.recallLatestQueued();

        expect(copied()).toEqual(["first"]);
        gone();
        await settled();
    });

    it("drops what the page put in the message box itself", async () => {
        hub.settings = { "agents:always_available": false };
        const { gone } = await holding("first");
        gone();
        await settled();

        expect(boxOf("agent-one")).toBe("first");
        expect(copied()).toEqual([]);
    });
});

// A quick-launch pane has no agent to keep a message for, so it goes into the pane's own box at once.
describe("a window that stays after all, when no agent could keep the message", () => {
    beforeEach(() => {
        meta = { agentId: "claude" };
        setComposerDraft(BLOCK_ID, ""); // the reload test above leaves its message there
    });

    it("has it in the box once", async () => {
        const { gone } = await holding("only once");

        const putBack = await settleHeldForClose(false);
        await putBack();

        expect(getComposerDraft(BLOCK_ID)).toBe("only once");
        gone();
    });

    it("gets its files back too", async () => {
        const files = [{ id: "a".repeat(64), name: "shot.png" }];
        const { commands, gone } = await holding();
        await commands.sendMessage("with a picture", true, null, files);

        const putBack = await settleHeldForClose(false);
        await putBack();

        expect(getComposerDraft(BLOCK_ID)).toBe("with a picture");
        expect(hub.restoreRefs.mock.calls).toEqual([[files]]);
        gone();
    });
});
