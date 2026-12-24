// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A message held in the pane while the agent works is kept by srv, per agent, so a reload of the window brings it
 * back as queued and sends it once. A second `useAgentCommands` on a fresh pane stands for the reloaded page; only
 * the RPC calls are stand-ins, and `kept` plays srv's table.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot } from "solid-js";

type Kept = { message_id: string; text: string; attachments?: unknown[]; resend?: boolean; waiting_ahead?: number; queued_at_ms?: number; unsent?: boolean };

const hub = vi.hoisted(() => ({
    kept: new Map<string, Kept[]>(),
    agentInput: vi.fn(),
    status: vi.fn(),
    withdraw: vi.fn(),
    takenBack: new Set<string>(),
    /** What srv keeps as the agent's composer draft. */
    agentDraft: "",
    trayEmpty: true,
    restoreRefs: vi.fn(async () => {}),
}));

vi.mock("../attachments/attachment-draft", () => ({
    getAttachmentDraft: () => ({ isEmpty: () => hub.trayEmpty, restoreRefs: hub.restoreRefs }),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        AgentHeldMessagesCommand: async (_c: unknown, cmd: { agent_id: string; add?: Kept; remove?: string }) => {
            let rows = hub.kept.get(cmd.agent_id) ?? [];
            if (cmd.add) rows = [...rows.filter((r) => r.message_id !== cmd.add!.message_id), cmd.add];
            const removed = !!cmd.remove && rows.some((r) => r.message_id === cmd.remove);
            if (cmd.remove) {
                rows = rows.filter((r) => r.message_id !== cmd.remove);
                hub.takenBack.add(cmd.remove);
            }
            hub.kept.set(cmd.agent_id, rows);
            return { messages: rows, removed };
        },
        AgentWithdrawCommand: (...args: unknown[]) => hub.withdraw(...args),
        AgentInputDraftCommand: async (_c: unknown, cmd: { text?: string }) => (cmd.text === undefined ? { text: hub.agentDraft } : {}),
        SetMetaCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/services", () => ({ BlockService: { GetControllerStatus: (id: string) => hub.status(id) } }));

import { useAgentCommands } from "./useAgentCommands";
import { RpcApi } from "@/app/store/rpc-api";
import { refusedSendOf } from "../failure/refused-send";
import { leavePaneAgent } from "../leave-pane-agent";
import { showUnsent } from "./held-kept";
import { registerComposerRestore } from "../composer-restore";
import { registerPane, unregisterPane, type AgentPaneModel } from "@/app/store/agent-pane-registration";
import { snapshot as paneSnapshot, __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";

const IMAGE = { path: "C:/a/shot.png", name: "shot.png", mime: "image/png", size: 3 } as never;
const blocks: string[] = [];

beforeEach(() => {
    hub.kept.clear();
    hub.takenBack.clear();
    // srv refuses a message that was taken back, by its id.
    hub.agentInput.mockReset().mockImplementation(async (_c: unknown, cmd: { message_id: string }) => {
        if (hub.takenBack.has(cmd.message_id)) throw new Error("message taken back: not sent");
    });
    hub.status.mockReset().mockResolvedValue({ turn_active: true });
    hub.withdraw.mockReset().mockResolvedValue({ withdrawn: true });
    hub.agentDraft = "";
    hub.trayEmpty = true;
    hub.restoreRefs.mockClear();
});
afterEach(() => {
    for (const id of blocks.splice(0)) unregisterPane(id);
    resetDocSlots();
    resetPaneStateSlots();
});

/** A pane showing `agentId`, mid-turn; its commands as the agent view builds them. */
function pane(blockId: string, agentId = "agent-1") {
    blocks.push(blockId);
    const model: AgentPaneModel = registerPane(blockId, { agentId });
    model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
    model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
    model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
    const meta: Record<string, unknown> = { agentId };
    const commands = useAgentCommands({
        blockId,
        model,
        block: () => ({ meta }),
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
    });
    return { commands, meta, model, pending: () => paneSnapshot(blockId)?.pending ?? [] };
}

const sent = () => hub.agentInput.mock.calls.map((c) => c[1] as { message: string; message_id: string; attachments?: unknown[] });

/** Type mid-turn, then reload: the first page is gone and a fresh one shows the same agent. */
async function typedThenReloaded(run: (p: ReturnType<typeof pane>) => Promise<void>, agentId = "agent-1", text = "after this step") {
    await createRoot(async (dispose) => {
        await pane("block-before").commands.sendMessage(text, /* wasAlreadyWorking */ true, null, [IMAGE]);
        dispose();
    });
    await createRoot(async (dispose) => {
        await run(pane("block-after", agentId));
        dispose();
    });
}

describe("a message held in the pane survives a reload", () => {
    it("comes back as queued with its images, waits mid-turn, and is sent once under its own id", async () => {
        await typedThenReloaded(async ({ commands, pending }) => {
            const id = hub.kept.get("agent-1")![0].message_id;

            await commands.restoreHeldMessages();

            expect(pending()).toMatchObject([{ id, text: "after this step", enqueuedWhileBusy: true, attachments: [IMAGE] }]);
            expect(commands.hasHeldMessages()).toBe(true);
            expect(sent()).toEqual([]);

            await commands.flushHeldMessages();
            await commands.restoreHeldMessages();
            await commands.flushHeldMessages();

            expect(sent()).toMatchObject([{ message: "after this step", message_id: id, attachments: [IMAGE] }]);
        });
    });

    it("keeps a Retry a Retry, so no second copy of it is recorded", async () => {
        await createRoot(async (dispose) => {
            await pane("block-before").commands.sendMessage("again", true, null, [], false, /* resend */ true);
            dispose();
        });
        await createRoot(async (dispose) => {
            const { commands } = pane("block-after");
            await commands.restoreHeldMessages();
            await commands.flushHeldMessages();
            expect(sent()).toMatchObject([{ message: "again", resend: true }]);
            dispose();
        });
    });

    it("is sent at once when the turn ended during the reload", async () => {
        hub.status.mockResolvedValue({ turn_active: false });
        await typedThenReloaded(async ({ commands }) => {
            await commands.restoreHeldMessages();
            expect(sent()).toMatchObject([{ message: "after this step" }]);
        });
    });

    it("shows one srv already holds behind the running turn as waiting, to take back, and does not send it again", async () => {
        // An agent that runs one process per turn: srv queues the message, keeps it and says where it is in the queue.
        await createRoot(async (dispose) => {
            const { commands } = pane("block-before");
            await commands.sendMessage("when this turn ends", true, null, [IMAGE]);
            await commands.flushHeldMessages();
            dispose();
        });
        const [row] = hub.kept.get("agent-1")!;
        expect(row, "the pane leaves the copy of a message srv took to srv").toBeDefined();
        hub.kept.set("agent-1", [{ ...row, waiting_ahead: 0 }]);
        hub.agentInput.mockClear();
        await createRoot(async (dispose) => {
            const { commands, pending } = pane("block-after");
            await commands.restoreHeldMessages();

            expect(pending()).toMatchObject([{ id: row.message_id, flushing: true, waiting: { ahead: 0 } }]);
            expect(commands.hasHeldMessages()).toBe(false);
            expect(await commands.recallLatestQueued()).toEqual({ text: "when this turn ends", attachments: [IMAGE] });
            expect(hub.withdraw).toHaveBeenCalledWith({}, { blockid: "block-after", message_id: row.message_id });
            expect(sent()).toEqual([]);
            dispose();
        });
    });

    it("keeps a send srv refused, unsent, until its text is back in the composer", async () => {
        vi.useFakeTimers();
        hub.agentInput.mockRejectedValue(new Error("no controller for block"));
        await createRoot(async (dispose) => {
            const { commands } = pane("block-before");
            await commands.sendMessage("refused", true);
            await commands.flushHeldMessages();
            expect(hub.kept.get("agent-1")).toMatchObject([{ text: "refused", unsent: true }]);
            await vi.advanceTimersByTimeAsync(1_100);
            expect(hub.kept.get("agent-1")).toEqual([]);
            dispose();
        });
        vi.useRealTimers();
    });

    it("keeps a refused message's copy when the person goes Back before its text is back with them", async () => {
        hub.agentInput.mockRejectedValue(new Error("no controller for block"));
        await createRoot(async (dispose) => {
            const { commands } = pane("block-before");
            await commands.sendMessage("refused", true);
            await commands.flushHeldMessages();
            await leavePaneAgent("block-before", { stop: async () => {}, setMeta: async () => {} });
            expect(hub.kept.get("agent-1")).toMatchObject([{ text: "refused", unsent: true }]);
            dispose();
        });
    });

    it("drops a refused message's copy once the same text is sent again", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("no controller for block"));
        await createRoot(async (dispose) => {
            const { commands } = pane("block-before");
            await commands.sendMessage("again", true);
            await commands.flushHeldMessages();
            const [first] = hub.kept.get("agent-1")!;
            await commands.sendMessage("again", true);
            await commands.flushHeldMessages();
            expect(hub.kept.get("agent-1")!.map((k) => k.message_id)).not.toContain(first.message_id);
            dispose();
        });
    });

    it("shows a refused message as a row once another message goes through", async () => {
        hub.agentInput.mockRejectedValueOnce(new Error("no controller for block"));
        await createRoot(async (dispose) => {
            const { commands, pending } = pane("block-before");
            await commands.sendMessage("first", true);
            await commands.flushHeldMessages();
            await commands.sendMessage("second", true);
            await commands.flushHeldMessages();
            await vi.waitFor(() => expect(pending().filter((m) => m.old).map((m) => m.text)).toEqual(["first"]));
            dispose();
        });
    });

    it("shows a message that couldn't be sent as one to Send or Remove, and never sends it by itself", async () => {
        hub.kept.set("agent-1", [
            { message_id: "m-send", text: "send me", unsent: true, queued_at_ms: Date.now() },
            { message_id: "m-drop", text: "drop me", unsent: true, queued_at_ms: Date.now() },
        ]);
        hub.status.mockResolvedValue({ turn_active: false });
        await createRoot(async (dispose) => {
            const { commands, pending } = pane("block-after");
            await commands.restoreHeldMessages();
            expect(pending().map((m) => [m.id, m.old, m.unsent])).toEqual([["m-send", true, true], ["m-drop", true, true]]);
            expect(sent()).toEqual([]);

            await commands.removeOldHeld("m-drop");
            await commands.sendOldHeld("m-send");

            expect(sent().map((c) => c.message_id)).toEqual(["m-send"]);
            expect(hub.kept.get("agent-1")!.map((k) => k.message_id)).toEqual(["m-send"]);
            dispose();
        });
    });

    it("turns a queued message srv gave up into a row to Send or Remove", async () => {
        await createRoot(async (dispose) => {
            const { commands, pending, model } = pane("block-before");
            await commands.sendMessage("queued", true);
            const [row] = pending();

            showUnsent("block-before", model, row.id);

            expect(pending()).toMatchObject([{ id: row.id, text: "queued", old: true, unsent: true }]);
            await commands.removeOldHeld(row.id);
            expect(pending()).toEqual([]);
            expect(hub.kept.get("agent-1")).toEqual([]);
            dispose();
        });
    });

    it("says which agent a message is for, so srv can refuse it for another", async () => {
        await createRoot(async (dispose) => {
            const { commands } = pane("block-before");
            await commands.sendMessage("for you", true);
            await commands.flushHeldMessages();
            expect(hub.agentInput.mock.calls[0][1]).toMatchObject({ agent_id: "agent-1" });
            dispose();
        });
    });

    it("is not sent while the pane is leaving the agent, and stays kept for it", async () => {
        await createRoot(async (dispose) => {
            const { commands } = pane("block-before");
            await commands.sendMessage("held", true);
            // The stop ends the turn, which is when a held message is sent.
            await leavePaneAgent("block-before", { stop: () => commands.flushHeldMessages() as Promise<void>, setMeta: async () => {} });
            expect(sent()).toEqual([]);
            expect(hub.kept.get("agent-1")).toHaveLength(1);
            dispose();
        });
    });

    it("keeps the copy of a send refused after the pane left the agent: nothing was handed back", async () => {
        await createRoot(async (dispose) => {
            const { commands, meta } = pane("block-before");
            await commands.sendMessage("held", true);
            hub.agentInput.mockImplementation(async () => {
                delete meta.agentId;
                throw new Error("no controller for block");
            });
            await commands.flushHeldMessages();
            expect(hub.agentInput).toHaveBeenCalledTimes(1);
            expect(hub.kept.get("agent-1")).toHaveLength(1);
            dispose();
        });
    });

    it("is not sent by a pane that now shows no agent, and stays kept", async () => {
        await createRoot(async (dispose) => {
            const { commands, meta, pending } = pane("block-before");
            await commands.sendMessage("held", true);
            delete meta.agentId;
            await commands.flushHeldMessages();
            expect(sent()).toEqual([]);
            expect(pending()).toEqual([]);
            expect(hub.kept.get("agent-1")).toHaveLength(1);
            dispose();
        });
    });

    it("taken back in one page, is dropped by another page showing the pane rather than shown as sent", async () => {
        await createRoot(async (dispose) => {
            const desktop = pane("block-desktop");
            await desktop.commands.sendMessage("not after all", true, null, [IMAGE]);
            const web = pane("block-web");
            await web.commands.restoreHeldMessages();

            desktop.commands.recallLatestQueued();
            await web.commands.flushHeldMessages();

            expect(web.pending()).toEqual([]);
            expect(web.commands.hasHeldMessages()).toBe(false);
            expect(refusedSendOf("block-web"), "nothing goes back to that page's composer").toBeUndefined();
            dispose();
        });
    });

    it("can still be taken back with ArrowUp, and is then not kept", async () => {
        await typedThenReloaded(async ({ commands }) => {
            await commands.restoreHeldMessages();
            expect(commands.recallLatestQueued()).toEqual({ text: "after this step", attachments: [IMAGE] });
            expect(hub.kept.get("agent-1")).toEqual([]);
        });
    });

    it("belongs to the agent, not the pane", async () => {
        await typedThenReloaded(async ({ commands, pending }) => {
            await commands.restoreHeldMessages();
            expect(pending()).toEqual([]);
        }, "agent-2");
    });

    it("never keeps a message the pane sends for AgentMux", async () => {
        await createRoot(async (dispose) => {
            await pane("block-before").commands.sendMessage("# Session Context", true, null, [], /* system */ true);
            expect(hub.kept.get("agent-1") ?? []).toEqual([]);
            dispose();
        });
    });
});

const HOUR = 60 * 60 * 1000;
const keptFor = (age: number, id: string, text: string): Kept => ({
    message_id: id,
    text,
    attachments: [IMAGE],
    queued_at_ms: Date.now() - age,
});
const settle = () => new Promise((r) => setTimeout(r, 0));

/** A pane opened, with no turn running, on an agent whose messages were kept long ago. */
async function openedOn(rows: Kept[], run: (p: ReturnType<typeof pane>, written: string[]) => Promise<void>) {
    hub.kept.set("agent-1", rows);
    hub.status.mockResolvedValue({ turn_active: false });
    const written: string[] = [];
    await createRoot(async (dispose) => {
        const p = pane("block-later");
        const unregister = registerComposerRestore("block-later", (text) => written.push(text));
        await p.commands.restoreHeldMessages();
        await settle();
        await run(p, written);
        unregister();
        dispose();
    });
}

describe("a message kept for more than an hour", () => {
    const rows = () => [keptFor(3 * HOUR, "old-1", "first"), keptFor(2 * HOUR, "old-2", "second")];

    it("does not send itself: it goes back into an empty composer, in order, with its attachments", async () => {
        await openedOn(rows(), async (p, written) => {
            expect(sent()).toEqual([]);
            expect(written).toEqual(["first\n\nsecond"]);
            expect(hub.restoreRefs).toHaveBeenCalledWith([IMAGE, IMAGE]);
            expect(p.pending()).toEqual([]);
            expect(hub.kept.get("agent-1")).toEqual([]);
        });
    });

    it("goes into one composer only when two windows open on the agent at once", async () => {
        hub.kept.set("agent-1", rows());
        hub.status.mockResolvedValue({ turn_active: false });
        const written: string[] = [];
        await createRoot(async (dispose) => {
            const windows = ["block-one", "block-two"].map((id) => ({ ...pane(id), stop: registerComposerRestore(id, (text) => written.push(text)) }));
            await Promise.all(windows.map((w) => w.commands.restoreHeldMessages()));
            await settle();
            expect(written).toEqual(["first\n\nsecond"]);
            expect(hub.restoreRefs).toHaveBeenCalledTimes(1);
            expect(windows.flatMap((w) => w.pending())).toEqual([]);
            expect(sent()).toEqual([]);
            for (const w of windows) w.stop();
            dispose();
        });
    });

    it("waits as a row of its own when the composer holds something, and does not go out with what is sent next", async () => {
        for (const busy of [() => (hub.agentDraft = "half typed"), () => (hub.trayEmpty = false)]) {
            hub.agentDraft = "";
            hub.trayEmpty = true;
            busy();
            hub.agentInput.mockClear();
            await openedOn(rows(), async (p, written) => {
                expect(written).toEqual([]);
                expect(p.pending().map((m) => [m.id, m.old, !!m.unsent])).toEqual([["old-1", true, false], ["old-2", true, false]]);
                await p.commands.flushHeldMessages();
                await p.commands.sendMessage("new words", true, null);
                await p.commands.flushHeldMessages();
                expect(sent().map((m) => m.message)).toEqual(["new words"]);
                expect(hub.kept.get("agent-1")?.map((r) => r.message_id)).toContain("old-1");
            });
            unregisterPane(blocks.pop()!);
        }
    });

    it("is sent when the person sends it, and forgotten when they remove it", async () => {
        hub.agentDraft = "half typed";
        await openedOn(rows(), async (p) => {
            await p.commands.sendOldHeld("old-2");
            await settle();
            expect(sent().map((m) => m.message_id)).toEqual(["old-2"]);
            expect(sent()[0].attachments).toEqual([IMAGE]);
            await p.commands.removeOldHeld("old-1");
            expect(p.pending().map((m) => m.id)).not.toContain("old-1");
            expect(hub.takenBack.has("old-1")).toBe(true);
            await p.commands.sendOldHeld("old-1");
            expect(sent()).toHaveLength(1);
        });
    });

    it("under an hour old is sent at once, as before", async () => {
        await openedOn([keptFor(HOUR / 6, "new-1", "a moment ago")], async (p, written) => {
            expect(sent().map((m) => m.message_id)).toEqual(["new-1"]);
            expect(written).toEqual([]);
        });
    });
});

describe("which pane holds a message, and a pane that opens before its controller", () => {
    it("tells srv the pane a message is kept in, so another pane on the agent doesn't take it", async () => {
        const call = vi.spyOn(RpcApi, "AgentHeldMessagesCommand");
        await createRoot(async (dispose) => {
            await pane("block-a").commands.sendMessage("hold me", true);
            dispose();
        });
        const added = call.mock.calls.map((c) => c[1]).filter((cmd) => cmd.add);
        expect(added.map((cmd) => cmd.blockid)).toEqual(["block-a"]);
        call.mockRestore();
    });

    it("waits for the pane's controller before sending, so a restart doesn't drop the message", async () => {
        // What srv answers before the controller is set up: the pane's id and nothing else.
        hub.status.mockResolvedValue({ blockid: "block-after", turn_active: false });
        await typedThenReloaded(async ({ commands }) => {
            const restoring = commands.restoreHeldMessages();
            await new Promise((resolve) => setTimeout(resolve, 700));
            expect(sent()).toEqual([]);
            hub.status.mockResolvedValue({ blockid: "block-after", shellprocstatus: "init", turn_active: false });
            await restoring;
            expect(sent()).toMatchObject([{ message: "after this step" }]);
        });
    });
});
