// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// @vitest-environment jsdom

/**
 * A message from a pane its agent has left, cut off from srv: its words and files reach that agent's draft once, also
 * when the window is reloaded before the connection is back. The pane's hook and send path are real; the RPC calls are
 * stand-ins, and one made while offline is never answered, as a call still queued in the page that a reload ends.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    drafts: new Map<string, string>(),
    files: new Map<string, { id: string; name: string }[]>(),
    agentInput: vi.fn(),
    offline: false,
    /** The next write of a draft reaches srv, and the connection takes its answer. */
    loseAnswer: false,
    /** srv no longer has the agent: it keeps nothing for it. */
    gone: false,
    socketOpen: true,
    /** Draft calls are answered once this resolves. */
    held: undefined as Promise<void> | undefined,
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (_c: unknown, d: unknown) => hub.agentInput(d),
        AgentInputDraftCommand: async (_c: unknown, d: { agent_id: string; text?: string; add_files?: { id: string; name: string }[]; take_files?: boolean }) => {
            if (hub.offline) return new Promise(() => {});
            await hub.held;
            if (hub.gone) return {};
            if (d.text !== undefined) {
                hub.drafts.set(d.agent_id, d.text);
                if (hub.loseAnswer) {
                    hub.loseAnswer = false;
                    throw new Error("EC-LOST: the connection to AgentMux closed before the answer came");
                }
            }
            let files = hub.files.get(d.agent_id) ?? [];
            if (d.add_files) hub.files.set(d.agent_id, (files = [...files, ...d.add_files.filter((f) => !files.some((h) => h.id === f.id))]));
            if (d.take_files) hub.files.delete(d.agent_id);
            return { text: hub.drafts.get(d.agent_id), saved_at: 1, files: d.add_files || d.take_files ? files : undefined };
        },
        SetMetaCommand: async () => {},
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/ws", async (original) => ({
    ...(await original<typeof import("@/app/store/ws")>()),
    get globalWS() {
        return { open: hub.socketOpen };
    },
}));
vi.mock("@/app/store/mos", async (original) => ({
    ...(await original<typeof import("@/app/store/mos")>()),
    getMuxObjectAtom: () => () => ({ meta }),
    reloadMuxObject: async () => ({ meta }),
}));

const BLOCK = "left-for-good";
let meta: Record<string, unknown> = {};
const file = { id: "f1", name: "plan.md" };
const CUT = "EC-LOST: the connection to AgentMux closed before the answer came";

/** The modules of one page. A second call, after `vi.resetModules`, is the page after a reload. */
async function page() {
    const { useAgentCommands } = await import("../hooks/useAgentCommands");
    const { registerPane, unregisterPane } = await import("@/app/store/agent-pane-registration");
    const { getComposerDraft, setComposerDraft } = await import("../reload-persistence");
    const { handOverOwedDrafts } = await import("./return-unsent");
    const model = registerPane(BLOCK, { agentId: "agent-1" });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    const { commands, close } = createRoot((close) => ({
        close,
        commands: useAgentCommands({
            blockId: BLOCK, model, block: () => ({ meta }), provider: () => undefined, documentNodes: () => [], log: () => {}, setAuthUrl: () => {},
            canRetry: () => false, loginWaiting: () => false, setAuthNotice: () => {}, notifyControllerHealthy: () => {}, forceControllerRefresh: async () => true,
            beginRecoveryFlow: () => {}, endRecoveryFlow: () => {}, isCancelled: () => false, resetCancelled: () => {}, isBackendTurnActive: () => false,
            isBackendTurnConfirmedIdle: () => true, backToPicker: async () => {},
        }),
    }));
    const busy = () => model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
    return { model, commands, close, busy, handOverOwedDrafts, getComposerDraft, setComposerDraft, unregisterPane };
}
type Page = Awaited<ReturnType<typeof page>>;
const tick = () => new Promise((resolve) => setTimeout(resolve, 5));

/** The pane leaves its agent while a send with a file is under way; the connection then cuts the send. */
async function cutAfterLeaving(p: Page): Promise<void> {
    let cut: (e: Error) => void = () => {};
    hub.agentInput.mockReturnValueOnce(new Promise((_r, reject) => (cut = reject)));
    void p.commands.sendWithState("see the plan", [file]);
    await tick();
    meta = {};
    hub.offline = true;
    cut(new Error(CUT));
    await tick();
}

/** The pane is closed with a message held behind the agent's turn, and the send of it is cut. */
async function closedWithHeld(p: Page): Promise<void> {
    p.busy();
    await p.commands.sendMessage("held words", true, null, [file]);
    hub.agentInput.mockImplementation(async () => {
        hub.offline = true;
        throw new Error(CUT);
    });
    p.unregisterPane(BLOCK);
    p.close();
    await tick();
}

/** The window is reloaded, and srv answers again. */
async function reloaded(): Promise<Page> {
    window.dispatchEvent(new Event("pagehide"));
    vi.resetModules();
    hub.offline = false;
    hub.socketOpen = true;
    const next = await page();
    await next.handOverOwedDrafts();
    return next;
}

beforeEach(() => {
    vi.resetModules();
    Object.assign(hub, { offline: false, loseAnswer: false, gone: false, socketOpen: true, held: undefined });
    hub.drafts.clear();
    hub.files.clear();
    hub.agentInput.mockReset().mockResolvedValue(undefined);
    meta = { agentId: "agent-1" };
    sessionStorage.clear();
});
afterEach(() => sessionStorage.clear());

describe.each([
    ["a send the pane left while it was under way", cutAfterLeaving, "see the plan"],
    ["a held message of a pane that was closed", closedWithHeld, "held words"],
])("%s, cut off", (_name, leaveAndCut, words) => {
    it("is in the agent's draft once, files too, after a reload before the reconnect", async () => {
        await leaveAndCut(await page());
        await reloaded();
        expect(hub.drafts.get("agent-1")).toBe(words);
        expect(hub.files.get("agent-1")).toEqual([file]);
    });

    it("goes behind a newer draft of the agent, which stays", async () => {
        await leaveAndCut(await page());
        hub.drafts.set("agent-1", "typed since");
        await reloaded();
        expect(hub.drafts.get("agent-1")).toBe(`typed since\n\n${words}`);
    });

    it("is handed over once: a later reload adds nothing", async () => {
        await leaveAndCut(await page());
        await reloaded();
        hub.drafts.set("agent-1", "");
        await reloaded();
        expect(hub.drafts.get("agent-1")).toBe("");
    });
});

describe("the draft write itself", () => {
    it("is not repeated when srv had it and only the answer was lost", async () => {
        const p = await page();
        hub.loseAnswer = true;
        let refuse: (e: Error) => void = () => {};
        hub.agentInput.mockReturnValueOnce(new Promise((_r, reject) => (refuse = reject)));
        void p.commands.sendWithState("see the plan", [file]);
        await tick();
        meta = {};
        refuse(new Error(CUT));
        await tick();
        expect(hub.drafts.get("agent-1")).toBe("see the plan");
        expect(hub.files.get("agent-1")).toEqual([file]);
    });

    it("leaves the words in the pane's box when srv keeps nothing for the agent any more", async () => {
        await cutAfterLeaving(await page());
        hub.gone = true;
        const next = await reloaded();
        expect(next.getComposerDraft(BLOCK)).toBe("see the plan");
    });
});

describe("a box of the pane with something typed in it", () => {
    async function typedThenCut(): Promise<void> {
        const p = await page();
        p.setComposerDraft(BLOCK, "half typed");
        await cutAfterLeaving(p);
    }

    it("has the words behind it after a reload, as it hides the agent's draft", async () => {
        await typedThenCut();
        const next = await reloaded();
        expect(next.getComposerDraft(BLOCK)).toBe("half typed\n\nsee the plan");
    });

    it("gets the words and files also when it opened before the draft had them", async () => {
        await cutAfterLeaving(await page());
        meta = { agentId: "agent-1" };
        window.dispatchEvent(new Event("pagehide"));
        vi.resetModules();
        hub.offline = false;
        let answer = () => {};
        hub.held = new Promise((resolve) => (answer = resolve));
        const next = await page();
        const handedOver = next.handOverOwedDrafts();
        const { registerComposerRestore } = await import("../composer-restore");
        const { getAttachmentDraft } = await import("../attachments/attachment-draft");
        const box: string[] = [];
        registerComposerRestore(BLOCK, (words) => box.push(words));
        answer();
        await handedOver;
        await tick();
        expect(box).toEqual(["see the plan"]);
        expect(getAttachmentDraft(BLOCK).items().map((i) => i.name)).toEqual(["plan.md"]);
    });

    it("is left alone when another agent has the pane by then", async () => {
        await typedThenCut();
        meta = { agentId: "agent-2" };
        const next = await reloaded();
        expect(next.getComposerDraft(BLOCK)).toBe("half typed");
        expect(hub.drafts.get("agent-1")).toBe("see the plan");
    });
});

describe("a pane closed while the connection is already down", () => {
    async function closedOffline(p: Page) {
        p.busy();
        await p.commands.sendMessage("held words", true, null, []);
        hub.agentInput.mockImplementation(() => new Promise(() => {}));
        hub.offline = true;
        hub.socketOpen = false;
        p.unregisterPane(BLOCK);
        p.close();
        await tick();
    }

    it("has its held message in the agent's draft after a reload, as it never left the window", async () => {
        await closedOffline(await page());
        await reloaded();
        expect(hub.drafts.get("agent-1")).toBe("held words");
    });
});
