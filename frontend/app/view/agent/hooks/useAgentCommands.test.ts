// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pins the fix for a real, user-reported bug: the pane showed "Working…"
 * forever whenever `AgentInputCommand` itself failed synchronously (no
 * controller registered for the block — e.g. right after a backend
 * restart, before the pane is reopened; the identity spawn gate blocking
 * on a bad credential; any network-level rejection) — completely
 * independent of whatever happens deeper in the agent's own turn
 * lifecycle. `handleSendMessage` (agent-view.tsx) dispatches `TurnStart`
 * OPTIMISTICALLY before this RPC call ever runs; the catch block used to
 * only remove the pending "ghost" row (`PendingMessageRejected`) and never
 * reverted `turnPhase`, so it stayed stuck at Submitting/Streaming with no
 * path back to Idle. See
 * REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_WORKING_2026_07_27.md.
 */

import { forgetRefusedSend, refusedSendOf, rememberRefusedSend } from "../failure/refused-send";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createRoot } from "solid-js";

const hub = vi.hoisted(() => ({
    agentInput: vi.fn(),
    dispatchSlashCommand: vi.fn(),
    setMeta: vi.fn(),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentInputCommand: (...args: unknown[]) => hub.agentInput(...args),
        SetMetaCommand: (...args: unknown[]) => hub.setMeta(...args),
        AttachmentsInfoCommand: async () => ({ items: [{ id: "a1", name: "shot.png", bytes: 3 }] }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// Only mocked where a test needs to control the slash-command outcome
// (or simulate a command calling ctx.clearAuthFailure()) — falls through to
// the real dispatcher (a "passthrough" outcome) whenever no test has set an
// implementation, so every other test's non-slash-command sends are
// unaffected.
vi.mock("../commands/dispatch", () => ({
    dispatchSlashCommand: (...args: unknown[]) => hub.dispatchSlashCommand(...args),
}));

import { useAgentCommands } from "./useAgentCommands";
import { getAttachmentDraft } from "../attachments/attachment-draft";
import { raiseFailure } from "../failure/failure-writer";
import { getComposerDraft, setComposerDraft } from "../reload-persistence";
import {
    registerPane,
    unregisterPane,
    type AgentPaneModel,
    type PaneRegistration,
} from "@/app/store/agent-pane-registration";
import type { DocumentNode } from "../../../agent-model/types";
import { snapshot as paneSnapshot, __resetAllSlots as resetPaneStateSlots } from "@/app/store/agent-pane-state-store";
import { __resetAllSlots as resetDocSlots } from "@/app/store/agent-document-store";
import type { PaneFailure } from "@/app/store/agent-pane-state/types";
import type { AgentFailure } from "@/types/rpc/AgentFailure";

/**
 * Wrap a bare AgentFailure in the PaneFailure envelope `sendMessage` now takes.
 *
 * The preserve path carries the WHOLE PaneFailure (not just `.data`) so
 * `turnAttempted` survives the guard's re-dispatch — capturing only the inner
 * failure discarded it structurally and silently flipped a pre-launch "Log in"
 * row into "Login Again" with retryAfterLogin:true. Defaults to `true` here
 * because every pre-existing test models a real, turn-following auth failure;
 * pass `false` for the pre-launch case.
 */
const asPane = (f: AgentFailure, turnAttempted = true): PaneFailure => ({
    data: f,
    at: 1,
    turnAttempted,
});

function fullRegistration(): PaneRegistration {
    return { agentId: "agent-1" };
}

const BLOCK_ID = "block-send-fail";

beforeEach(() => {
    hub.agentInput.mockReset();
    hub.dispatchSlashCommand.mockReset().mockResolvedValue({ kind: "passthrough" });
    hub.setMeta.mockReset().mockResolvedValue(undefined);
});
afterEach(() => {
    unregisterPane(BLOCK_ID);
    resetDocSlots();
    resetPaneStateSlots();
});

describe("useAgentCommands — turnPhase recovery on a failed send", () => {
    it("resets turnPhase to Idle when the idle-send AgentInputCommand rejects", async () => {
        hub.agentInput.mockRejectedValue(new Error("no controller for block"));
        const model = registerPane(BLOCK_ID, fullRegistration());
        // Move past InitPending — a fresh pane blocks sendMessage entirely
        // until its history fetch resolves. TurnStart also requires a
        // subscribed stream (state.lastEventMs != null) — mirrors what a
        // real mount does before the user can ever send.
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // Mirrors handleSendMessage's optimistic TurnStart before calling
            // commands.sendMessage — see agent-view.tsx.
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).not.toBe("Idle");

            await commands.sendMessage("u there", false);

            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            expect(paneSnapshot(BLOCK_ID)?.pending).toEqual([]);
            dispose();
        });
    });

    // The agent is open in another pane: the pane goes back to idle and the refused text is kept, so the
    // failure row's Move here can send it. The pending bubble is still taken off the conversation.
    it("keeps the text of a send refused because the agent is open in another pane", async () => {
        hub.agentInput.mockRejectedValue(
            new Error("This conversation is already open in another pane (block 96a441d2). Close it there, or switch to it, instead of opening a second copy."),
        );
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("u there", false);

            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            expect(paneSnapshot(BLOCK_ID)?.pending).toEqual([]);
            expect(refusedSendOf(BLOCK_ID)).toEqual({ text: "u there", attachments: [] });
            dispose();
        });
        forgetRefusedSend(BLOCK_ID);
    });

    // The pane's own start-up document, refused the same way, is still AgentMux's when Move here sends it.
    it("keeps that a refused send was AgentMux's own message", async () => {
        hub.agentInput.mockRejectedValue(
            new Error("This conversation is already open in another pane (block 96a441d2). Close it there, or switch to it, instead of opening a second copy."),
        );
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("# Session Context", false, null, [], true);
            expect(refusedSendOf(BLOCK_ID)).toEqual({ text: "# Session Context", attachments: [], system: true });
            dispose();
        });
        forgetRefusedSend(BLOCK_ID);
    });

    // A refusal with no failure row has no Retry and no Dismiss: nothing would ever offer the message again.
    describe("a refused send", () => {
        const file = { id: "a1", name: "shot.png" };

        async function refuse(during?: (model: AgentPaneModel) => void, refused = true): Promise<void> {
            const model = registerPane(BLOCK_ID, fullRegistration());
            model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
            model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
            hub.agentInput.mockImplementation(async () => {
                during?.(model);
                if (refused) throw new Error("Attachments need a working folder");
            });
            await createRoot(async (dispose) => {
                const commands = useAgentCommands({
                    blockId: BLOCK_ID,
                    model,
                    block: () => undefined,
                    provider: () => undefined,
                    documentNodes: () => [],
                    log: () => {},
                    setAuthUrl: () => {},
                    canRetry: () => false,
                    loginWaiting: () => false,
                    setAuthNotice: () => {},
                    notifyControllerHealthy: () => {},
                    forceControllerRefresh: async () => true,
                    beginRecoveryFlow: () => {},
                    endRecoveryFlow: () => {},
                    isCancelled: () => false,
                    resetCancelled: () => {},
                    isBackendTurnActive: () => false,
                    isBackendTurnConfirmedIdle: () => true,
                    backToPicker: async () => {},
                });
                model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
                await commands.sendMessage("see this", false, null, [file]);
                dispose();
            });
        }

        beforeEach(() => vi.useFakeTimers());
        afterEach(() => {
            vi.useRealTimers();
            forgetRefusedSend(BLOCK_ID);
            setComposerDraft(BLOCK_ID, "");
            getAttachmentDraft(BLOCK_ID).removeAll();
        });

        // Else the pane, which gives an unoffered message back to the composer, would give back one that is being sent.
        it("that is sent again is not kept while it is on its way, and is kept anew if refused", async () => {
            rememberRefusedSend(BLOCK_ID, { text: "see this", attachments: [file] });
            let onTheWay: unknown = "not sent";
            await refuse(() => (onTheWay = refusedSendOf(BLOCK_ID)));
            expect(onTheWay).toBeUndefined();
            expect(refusedSendOf(BLOCK_ID)).toEqual({ text: "see this", attachments: [file] });
        });

        it("kept before is left kept while another message is sent", async () => {
            rememberRefusedSend(BLOCK_ID, { text: "an earlier one", attachments: [] });
            let onTheWay: unknown = "not sent";
            await refuse(() => (onTheWay = refusedSendOf(BLOCK_ID)));
            expect(onTheWay).toEqual({ text: "an earlier one", attachments: [] });
        });

        it("kept before goes back to the composer when another message gets through, and is not dropped", async () => {
            rememberRefusedSend(BLOCK_ID, { text: "typed while signed out", attachments: [] });
            await refuse(undefined, false);
            await vi.advanceTimersByTimeAsync(2_000);
            expect(getComposerDraft(BLOCK_ID)).toBe("typed while signed out");
            expect(refusedSendOf(BLOCK_ID)).toBeUndefined();
        });

        it("with no failure row puts its text and files back in the composer, and keeps no copy", async () => {
            await refuse();
            await vi.advanceTimersByTimeAsync(2_000);
            expect(getComposerDraft(BLOCK_ID)).toBe("see this");
            expect(getAttachmentDraft(BLOCK_ID).items().map((i) => i.name)).toEqual(["shot.png"]);
            expect(refusedSendOf(BLOCK_ID)).toBeUndefined();
        });

        const row = (code: AgentFailure["code"]) => (model: AgentPaneModel) =>
            raiseFailure(model, { source: "live", failure: { code, title: "t", detail: "", retryable: false } as AgentFailure, at: Date.now() });

        it.each(["rate_limited", "auth", "unknown_non_zero"] as const)("with a row that can send it (%s) is kept, and the composer is left alone", async (code) => {
            await refuse(row(code));
            await vi.advanceTimersByTimeAsync(2_000);
            expect(refusedSendOf(BLOCK_ID)).toEqual({ text: "see this", attachments: [file] });
            expect(getComposerDraft(BLOCK_ID) ?? "").toBe("");
        });

        // `spawn_failure` is what a container agent gets while Docker is not running.
        it.each(["spawn_failure", "context_exceeded", "agent_deleted"] as const)("with a row that has no way to send it (%s) goes back to the composer", async (code) => {
            await refuse(row(code));
            await vi.advanceTimersByTimeAsync(2_000);
            expect(getComposerDraft(BLOCK_ID)).toBe("see this");
            expect(getAttachmentDraft(BLOCK_ID).items().map((i) => i.name)).toEqual(["shot.png"]);
            expect(refusedSendOf(BLOCK_ID)).toBeUndefined();
        });
    });

    it("does NOT reset turnPhase when a held (queued-while-busy) message's flush rejects — a real turn is already in flight", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // A real turn is genuinely active (e.g. the agent is streaming
            // the first message) — queue a second message behind it.
            hub.agentInput.mockResolvedValueOnce(undefined);
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("first message", false);
            await commands.sendMessage("held message", true);
            expect(commands.hasHeldMessages()).toBe(true);

            const busyPhase = paneSnapshot(BLOCK_ID)?.turnPhase.kind;
            expect(busyPhase).not.toBe("Idle");

            // The flush's own delivery fails — the ALREADY-active turn above
            // must not be cut short by this unrelated failure.
            hub.agentInput.mockRejectedValueOnce(new Error("transient send failure"));
            await commands.flushHeldMessages();

            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe(busyPhase);
            dispose();
        });
    });
});

describe("useAgentCommands — fast-fail when the pane is already known-unauthenticated (retro-send-while-unauthenticated-2026-07-28.md)", () => {
    it("never calls AgentInputCommand when canRetry() is true, and reverts turnPhase immediately", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const setAuthNotice = vi.fn();

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                // The pane is already showing the mount-time "Log in" bar —
                // this is the exact known-bad state this fix targets.
                canRetry: () => true,
                loginWaiting: () => false,
                setAuthNotice,
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // Mirrors handleSendMessage's optimistic TurnStart before calling
            // commands.sendMessage — see agent-view.tsx.
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).not.toBe("Idle");

            await commands.sendMessage("u there", false);

            // The whole point: no CLI spawn was ever attempted for a pane the
            // UI already knows is logged out.
            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            expect(paneSnapshot(BLOCK_ID)?.pending).toEqual([]);
            expect(setAuthNotice).toHaveBeenCalledWith(expect.stringContaining("logged in"));
            dispose();
        });
    });

    // PLAN_LOGIN_CTA_SURFACE_CONSOLIDATION_2026_09_02 (manoz on review): the
    // synthetic pre-flight auth row is DISMISSIBLE, and by design it does not
    // re-raise itself (it is driven by canRetry TRANSITIONS only, so Dismiss
    // would otherwise re-fire instantly and make the row undismissable). That
    // makes this notice the user's only remaining feedback after a dismiss —
    // so the condition it is gated on is load-bearing, not incidental.
    //
    // It fires precisely when `state.failure` is null (`!liveAuthFailure`),
    // i.e. exactly when NO row is on screen. Anyone "simplifying" that
    // condition turns dismiss into a silent dead composer. This pins it.
    it("still surfaces a visible authNotice after the pre-flight auth row is dismissed (canRetry true, no state.failure)", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const setAuthNotice = vi.fn();

        // Raise the synthetic pre-flight row, then dismiss it — the exact state
        // the consolidation introduced (previously the undismissable blue bar).
        model.dispatchPane(
            {
                type: "FailureObserved",
                at: Date.now(),
                turnAttempted: false,
                failure: { code: "auth", title: "Not signed in", detail: "", retryable: true },
            },
            "system",
        );
        expect(paneSnapshot(BLOCK_ID)?.failure).not.toBeNull();
        model.dispatchPane({ type: "FailureCleared" }, "user");
        expect(paneSnapshot(BLOCK_ID)?.failure).toBeNull();

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                // Still unauthenticated — the row was dismissed, not resolved.
                canRetry: () => true,
                loginWaiting: () => false,
                setAuthNotice,
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("u there", false);

            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(setAuthNotice).toHaveBeenCalledWith(expect.stringContaining("logged in"));
            // Must NOT point at a button that isn't rendered any more — the
            // standalone "Log in" bar this copy referenced was deleted.
            expect(setAuthNotice).not.toHaveBeenCalledWith(expect.stringContaining("below"));
            dispose();
        });
    });

    it("does not fast-fail a held message flush when canRetry() only became true after the turn was already running", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        let retry = false;

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => retry,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // A real turn starts while still authenticated.
            hub.agentInput.mockResolvedValueOnce(undefined);
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("first message", false);
            await commands.sendMessage("held message", true);
            expect(commands.hasHeldMessages()).toBe(true);
            const busyPhase = paneSnapshot(BLOCK_ID)?.turnPhase.kind;

            // Auth expires mid-turn (e.g. a 401 flips canRetry — unrelated to
            // this specific held flush, which is for the SAME already-running
            // turn). initiatesTurn is false for a flush, so even if this path
            // were hit it must not cut the active turn short.
            retry = true;
            hub.agentInput.mockClear();
            hub.agentInput.mockResolvedValueOnce(undefined);
            await commands.flushHeldMessages();

            // The held message must actually be attempted, not silently
            // dropped by the fast-fail guard — a prior version of this guard
            // applied unconditionally and ejected the queued message here
            // without ever calling AgentInputCommand (Codex P1 on PR #2338).
            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "held message" }),
            );
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe(busyPhase);
            dispose();
        });
    });

    it("rejects a message that is already known-bad at queue time IMMEDIATELY, without ever entering the held queue, and without touching the active turn", async () => {
        // deliverToBackend's guard is deliberately gated on initiatesTurn
        // (always false for a flush), so it never sees a flushed item at
        // all — nothing else checks whether THIS specific message was
        // queued while the pane already knew it was logged out. A
        // controller reporting an active turn (wasAlreadyWorking=true)
        // while canRetry()/loginWaiting() is ALSO true is a real, reachable
        // combination (these are tracked by independent signals with no
        // invariant enforcing "active turn implies good auth") — e.g. a
        // reopened pane whose backend turn is genuinely still streaming
        // while its OWN mount-time auth check independently reports
        // auth_failed. Codex P2 on PR #2338 (sixth re-review).
        //
        // Rejects IMMEDIATELY rather than queueing-then-rejecting-at-flush:
        // flushHeldMessages would unconditionally reject this exact item
        // anyway, but only once some LATER trigger (a tool-call boundary or
        // turn-end) happens to run it — a tool-less or stuck turn might
        // never fire that trigger, leaving the message stuck in the "send
        // now" panel with no feedback indefinitely. codex P2 on PR #2338
        // (twenty-fourth re-review).
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => true,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // A turn is already active (independent of canRetry — see the
            // comment above).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            const busyPhase = paneSnapshot(BLOCK_ID)?.turnPhase.kind;
            await commands.sendMessage("held while known-bad", true);

            // Rejected immediately — never entered the held queue at all.
            expect(commands.hasHeldMessages()).toBe(false);
            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.pending).toEqual([]);
            // The already-active turn must not be cut short by this
            // unrelated-to-it rejection.
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe(busyPhase);
            dispose();
        });
    });

    it("still rejects a held message known-bad at queue time even if a later-FAILED recovery cleared loginWaiting() without setting canRetry() (codex P1 on PR #2338, sixteenth re-review)", async () => {
        // A prior version of this code re-checked LIVE canRetry()/
        // loginWaiting() at flush time to avoid over-rejecting a message
        // that recovered — but relogin()/loginViaTerminal()'s
        // default retryAfterLogin:true failure path clears loginWaiting()
        // and never sets canRetry() back to true, so both signals read
        // false after a recovery attempt FAILS too, not just when it
        // succeeds. The live re-check let a still-known-bad message through
        // in exactly that case. Must always reject once flagged bad at
        // queue time — never re-derive "is it fixed now" from these two
        // signals alone.
        //
        // Exercised via the blocked-deferred-refresh hold (idle-send path),
        // not the busy-path hold: codex P2 on PR #2338 (twenty-fourth
        // re-review) made the busy path reject a known-bad-at-queue-time
        // message IMMEDIATELY rather than queueing it — that scenario can
        // no longer reach heldQueue with authWasKnownBadAtQueueTime: true
        // at all, so the frozen-flag protection this test pins is only
        // still reachable via the OTHER push site (which intentionally does
        // NOT immediate-reject, since canRetry()/loginWaiting() being true
        // there can mean the SAME in-flight recovery this hold is already
        // waiting on).
        let loginWaitingNow = true;
        let backendConfirmedIdle = false;
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => loginWaitingNow,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => backendConfirmedIdle,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now) —
            // an UNRELATED deferred refresh is what blocks the send below.
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A fresh idle send is held because the deferred refresh is
            // still blocked; loginWaiting() is ALSO true right now (a
            // separate, unrelated recovery attempt), captured into
            // authWasKnownBadAtQueueTime.
            await commands.sendMessage("held during a recovery attempt", /* wasAlreadyWorking */ false);
            expect(commands.hasHeldMessages()).toBe(true);

            // The unrelated recovery attempt FAILS: loginWaiting() clears,
            // but canRetry() was never set true (default
            // retryAfterLogin:true). The backend now confirms idle, so the
            // deferred refresh this hold was actually waiting on runs (and
            // succeeds) — isolating this test to the authWasKnownBadAtQueueTime
            // frozen-flag concern, not authFailureToPreserve (covered by
            // its own dedicated test).
            loginWaitingNow = false;
            backendConfirmedIdle = true;
            await commands.flushPendingControllerRefresh();
            await new Promise((resolve) => setTimeout(resolve, 0));

            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(commands.hasHeldMessages()).toBe(false);
            dispose();
        });
    });

    it("rejects a held message queued while healthy if the SAME turn later fails with a live auth error before flush (reagent P1 on PR #2338, sixteenth re-review)", async () => {
        // authWasKnownBadAtQueueTime is false here — the turn was genuinely
        // healthy when this message was queued. But FailureObserved (a
        // mid-turn 401/403) ends the turn (Done) without touching
        // canRetry/loginWaiting, and deliverToBackend's own guard never
        // runs for a flushed item (initiatesTurn is always false) — so
        // without an independent live-failure check, this held message
        // would sail straight through to AgentInputCommand on the exact
        // credential that just failed.
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("held behind a healthy turn", true);
            expect(commands.hasHeldMessages()).toBe(true);

            // The turn this message was riding along with now fails with a
            // live auth error.
            model.dispatchPane(
                { type: "FailureObserved", failure: { code: "auth", title: "Not logged in", detail: "401", retryable: true }, at: Date.now() },
                "system",
            );

            await commands.flushHeldMessages();

            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(commands.hasHeldMessages()).toBe(false);
            dispose();
        });
    });

    it("still fast-fails a turn-initiating send while loginWaiting() is true, even though canRetry() already flipped false", async () => {
        // Mirrors relogin()'s own sequencing: canRetry is cleared the
        // INSTANT the mount-time "Log in" button is clicked — well before
        // the OAuth attempt (up to 5 minutes) actually resolves. Codex P1
        // (re-review of PR #2338): canRetry() alone left that whole window
        // unguarded.
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const setAuthNotice = vi.fn();

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => true,
                setAuthNotice,
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("u there", false);

            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            expect(setAuthNotice).toHaveBeenCalledWith(expect.stringContaining("Not logged in"));
            dispose();
        });
    });

    it("blocks a turn-initiating send while loginWaiting() is true even for a just-succeeded recovery's own auto-retry (no more trustedAfterRecovery bypass)", async () => {
        // Codex P1 on PR #2338 (fourteenth re-review): an earlier version
        // bypassed loginWaiting() here via a trustedAfterRecovery flag,
        // reasoning that a DIFFERENT overlapping recovery flow's own
        // uncertainty had no bearing on THIS flow's confirmed success. That
        // missed that relogin()/loginViaTerminal() all
        // unconditionally force-restart the controller once THEY finish —
        // killing the very turn the bypass just let start. The flag was
        // removed; this send must block like any other while a sibling
        // recovery flow is still active, and will succeed once
        // retryLastTurn fires again from whichever flow finishes last.
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => true,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("u there", false);

            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            dispose();
        });
    });

    it("fast-fails a turn-initiating send when the caller captured a live auth failure, and restores the failure banner instead of a generic notice", async () => {
        // Neither canRetry nor loginWaiting reflects a mid-turn 401/403 —
        // that's the separate failure-banner mechanism (state.failure with
        // data.code === "auth"). agent-view.tsx's handleSendMessage captures
        // this BEFORE dispatching TurnStart (which unconditionally clears
        // state.failure) and passes it through as sendMessage's third arg.
        // Codex P1 on PR #2338 (second re-review). Re-dispatching the SAME
        // failure (rather than a generic authNotice referencing a "Log in"
        // button that isn't shown here) preserves the "Login Again"/"Use
        // existing login" actions the banner already offers (Codex P1,
        // third re-review).
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const setAuthNotice = vi.fn();
        const authFailure: AgentFailure = { code: "auth", title: "Not logged in", detail: "401 from provider", retryable: true };

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice,
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("u there", false, asPane(authFailure));

            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            expect(setAuthNotice).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.failure?.data).toEqual(authFailure);
            dispose();
        });
    });

});

// Codex P1 on PR #2338 (ninth re-review): a live "auth" failure captured
// as authFailureToPreserve must survive a purely LOCAL command (bang or a
// slash command the dispatcher marks "handled") that never reaches
// deliverToBackend at all — otherwise it just vanishes (TurnStart already
// cleared state.failure to let the local command run), and the caller's
// NEXT normal send captures a null authFailureToPreserve with
// canRetry/loginWaiting both still false (mid-turn auth failures never
// touch either), so the guard lets it through to the still-known-bad
// credential.
describe("useAgentCommands — authFailureToPreserve survives a local command", () => {
    const authFailure: AgentFailure = { code: "auth", title: "Not logged in", detail: "401 from provider", retryable: true };

    const setup = () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        return model;
    };

    const makeOpts = (model: ReturnType<typeof registerPane>) => ({
        blockId: BLOCK_ID,
        model,
        block: () => undefined,
        provider: () => undefined,
        documentNodes: () => [],
        log: () => {},
        setAuthUrl: () => {},
        canRetry: () => false,
        loginWaiting: () => false,
        setAuthNotice: () => {},
        notifyControllerHealthy: () => {},
        forceControllerRefresh: async () => true,
        beginRecoveryFlow: () => {},
        endRecoveryFlow: () => {},
        isCancelled: () => false,
        resetCancelled: () => {},
        isBackendTurnActive: () => false,
        isBackendTurnConfirmedIdle: () => true,
        backToPicker: async () => {},
    });

    it("restores the failure banner after a bang command (!pwd) — bang commands never resolve auth", async () => {
        const model = setup();
        await createRoot(async (dispose) => {
            const commands = useAgentCommands(makeOpts(model));
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("!pwd", false, asPane(authFailure));

            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.failure?.data).toEqual(authFailure);
            dispose();
        });
    });

    it("restores the failure banner after an unrelated handled slash command (e.g. /help)", async () => {
        hub.dispatchSlashCommand.mockResolvedValue({ kind: "handled" });
        const model = setup();
        await createRoot(async (dispose) => {
            const commands = useAgentCommands(makeOpts(model));
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/help", false, asPane(authFailure));

            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.failure?.data).toEqual(authFailure);
            dispose();
        });
    });

    it("does NOT restore the failure banner when the command itself resolves it (ctx.clearAuthFailure(), as /login's success path does)", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { clearAuthFailure: () => void }) => {
            ctx.clearAuthFailure();
            return { kind: "handled" };
        });
        const model = setup();
        await createRoot(async (dispose) => {
            const commands = useAgentCommands(makeOpts(model));
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", false, asPane(authFailure));

            expect(hub.agentInput).not.toHaveBeenCalled();
            // Restoring the stale pre-command failure here would resurrect a
            // banner over a credential /login just fixed.
            expect(paneSnapshot(BLOCK_ID)?.failure).toBeNull();
            dispose();
        });
    });

    it("restores the failure banner when the slash-command dispatcher itself throws", async () => {
        hub.dispatchSlashCommand.mockRejectedValue(new Error("boom"));
        const model = setup();
        await createRoot(async (dispose) => {
            const commands = useAgentCommands(makeOpts(model));
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/whatever", false, asPane(authFailure));

            expect(paneSnapshot(BLOCK_ID)?.failure?.data).toEqual(authFailure);
            dispose();
        });
    });

    // reagentx P1 on PR #2338 (thirty-fifth re-review): ctx.clearAuthFailure()
    // is named and documented as clearing an AUTH-specific failure, but used
    // to dispatch the same unconditional FailureCleared the reducer applies
    // regardless of code — an unrelated live failure (e.g. rate_limited)
    // that arrives independently (useAgentFailure.ts's own AgentFailure
    // subscription) while a /login attempt is still running would be
    // silently dismissed the moment /login succeeds, even though that
    // unrelated problem was never actually resolved.
    it("does NOT clear an unrelated LIVE non-auth failure when the command calls ctx.clearAuthFailure()", async () => {
        const rateLimited: AgentFailure = { code: "rate_limited", title: "Rate limited", detail: "429", retryable: true };
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { clearAuthFailure: () => void }) => {
            // Simulates an UNRELATED failure arriving live, independently,
            // while this command (e.g. /login's OAuth poll) is still
            // running — mirrors useAgentFailure.ts's own AgentFailure
            // subscription dispatching FailureObserved for a completely
            // different reason.
            model.dispatchPane({ type: "FailureObserved", failure: rateLimited, at: Date.now() }, "system");
            ctx.clearAuthFailure();
            return { kind: "handled" };
        });
        const model = setup();
        await createRoot(async (dispose) => {
            const commands = useAgentCommands(makeOpts(model));
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            // No auth failure was showing at send time — mirrors the
            // ordinary /login-on-a-healthy-pane case.
            await commands.sendMessage("/login", false, null);

            expect(paneSnapshot(BLOCK_ID)?.failure?.data).toEqual(rateLimited);
            dispose();
        });
    });

    // reagentx P1 on PR #2338 (thirty-ninth re-review): restoreAuthFailureIfUnresolved
    // dispatched FailureObserved unconditionally, even when wasAlreadyWorking
    // is true (handleSendMessage in agent-view.tsx captures authFailureToPreserve
    // from LIVE state.failure regardless of wasAlreadyWorking, and only
    // dispatches TurnStart — the thing that would need "unresolving" — when
    // wasAlreadyWorking is false). If a stale "auth" failure was observed
    // while idle (leaving turnPhase untouched) and the pane later resumed to
    // a genuinely active turn via ReconcileTurnActive (which never touches
    // state.failure), wasAlreadyWorking reads true and authFailureToPreserve
    // is non-null simultaneously. The reducer's FailureObserved case
    // unconditionally ends any currently-"working" turnPhase — so running a
    // bang command in that state would silently terminate the real active
    // turn as a side effect of merely restoring the stale banner.
    it("does NOT terminate a genuinely active turn when a bang command restores a stale auth banner captured while wasAlreadyWorking is true", async () => {
        const model = setup();
        await createRoot(async (dispose) => {
            const commands = useAgentCommands(makeOpts(model));
            // A REAL turn is genuinely active — NOT an optimistic dispatch
            // for this bang command (wasAlreadyWorking is passed as true
            // below, so handleSendMessage's caller never dispatched
            // TurnStart on this command's behalf).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            const busyPhase = paneSnapshot(BLOCK_ID)?.turnPhase.kind;
            expect(busyPhase).not.toBe("Idle");

            await commands.sendMessage("!pwd", /* wasAlreadyWorking */ true, asPane(authFailure));

            // The genuinely active turn must survive — restoring a stale
            // auth banner is not a valid reason to end it.
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe(busyPhase);
            dispose();
        });
    });
});

// Codex P2 on PR #2338 (tenth re-review): the auth guard originally ran
// ONLY once, before the runtime-args SetMetaCommand round-trip — a real
// async gap another recovery flow (or a mid-turn auth failure) can land in
// between that check and the actual AgentInputCommand send. canRetry()
// flipping true during that window must still block the send, not just be
// caught by the (already-passed) earlier check.
describe("useAgentCommands — re-checks the live auth guard immediately before the send", () => {
    const PROVIDER = { id: "claude", controllerType: "subprocess", launchArgs: [] } as any;

    it("blocks the send when canRetry() flips true during the SetMetaCommand round-trip", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        let canRetryNow = false;
        // Simulates a DIFFERENT recovery flow (or a mount-time auth_failed
        // classification) landing while this send's own SetMetaCommand RPC
        // is still in flight.
        hub.setMeta.mockImplementation(async () => {
            canRetryNow = true;
        });

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => PROVIDER,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => canRetryNow,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("u there", false);

            expect(hub.setMeta).toHaveBeenCalledOnce();
            // The stale (canRetry() was false) first check must not be the
            // last word — the second, live re-check right before the send
            // must catch it.
            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            dispose();
        });
    });

    it("still sends normally when auth stays good across the round-trip", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        hub.agentInput.mockResolvedValueOnce(undefined);

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => PROVIDER,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("u there", false);

            expect(hub.agentInput).toHaveBeenCalledOnce();
            dispose();
        });
    });

    it("blocks the send when a NEW live auth failure arrives during the SetMetaCommand round-trip, even with no captured authFailureToPreserve (codex P2 on PR #2338, nineteenth re-review)", async () => {
        // No auth failure existed at the pre-TurnStart capture
        // (authFailureToPreserve stays null for the whole call) — but one
        // arrives mid-flight. canRetry()/loginWaiting() are NOT updated by
        // a mid-turn 401/403 either, so without a live re-read of
        // state.failure inside checkAuthGuard, nothing catches this.
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        hub.setMeta.mockImplementation(async () => {
            model.dispatchPane(
                { type: "FailureObserved", failure: { code: "auth", title: "Not logged in", detail: "401", retryable: true }, at: Date.now() },
                "system",
            );
        });

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => PROVIDER,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("u there", false, /* authFailureToPreserve */ null);

            expect(hub.setMeta).toHaveBeenCalledOnce();
            expect(hub.agentInput).not.toHaveBeenCalled();
            dispose();
        });
    });
});

// Codex P1 on PR #2338 (eleventh re-review): a live paneSnapshot(...).turnPhase
// read inside buildCommandContext's isTurnActive would see the OPTIMISTIC
// TurnStart that handleSendMessage (agent-view.tsx) dispatches before ever
// calling sendMessage — even for the ordinary case of typing /login on a
// genuinely idle pane. That reports isTurnActive() === true unconditionally,
// permanently defeating login.ts's active-turn check for the most common
// path (an idle pane) and reproducing the exact stale-controller bug
// forceControllerRefresh was added to /login to fix.
describe("useAgentCommands — ctx.isTurnActive() reflects the pre-TurnStart snapshot", () => {
    it("reads false for a slash command sent while the pane was genuinely idle, even though the caller already dispatched an optimistic TurnStart", async () => {
        let observedIsTurnActive: boolean | undefined;
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { isTurnActive: () => boolean }) => {
            observedIsTurnActive = ctx.isTurnActive();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // Mirrors handleSendMessage exactly: capture wasAlreadyWorking
            // BEFORE dispatching the optimistic TurnStart (pane was idle),
            // then dispatch it, then call sendMessage — same order as
            // agent-view.tsx's real call site.
            const wasAlreadyWorking = false;
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", wasAlreadyWorking);

            expect(observedIsTurnActive).toBe(false);
            dispose();
        });
    });

    it("reads true for a slash command sent while a real turn was already streaming", async () => {
        let observedIsTurnActive: boolean | undefined;
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { isTurnActive: () => boolean }) => {
            observedIsTurnActive = ctx.isTurnActive();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // A turn is already genuinely in flight (wasAlreadyWorking=true) —
            // handleSendMessage does NOT re-dispatch TurnStart in this case.
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            expect(observedIsTurnActive).toBe(true);
            dispose();
        });
    });

    it("reads the LIVE (now-idle) state, not the frozen initial true, if the turn ends before the command checks isTurnActive() again", async () => {
        // Codex P1 on PR #2338 (fourteenth re-review): /login's own OAuth
        // poll can run for up to 5 minutes. If the turn that was active at
        // submission time ends DURING that wait, a frozen `true` would keep
        // reporting active long after the only edge that flushes a
        // deferred refresh (turn-just-ended) has already passed — stranding
        // the refresh forever.
        let firstCheck: boolean | undefined;
        let secondCheck: boolean | undefined;
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { isTurnActive: () => boolean }) => {
            firstCheck = ctx.isTurnActive();
            // Simulates the ORIGINAL turn ending while /login's own poll is
            // still running — an independent event, unrelated to /login's
            // own (never re-dispatched, since wasAlreadyWorking was true)
            // TurnStart.
            model.dispatchPane({ type: "ReconcileTurnActive", at: Date.now(), active: false }, "system");
            secondCheck = ctx.isTurnActive();
            return { kind: "handled" };
        });

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            // Promote Submitting -> Streaming so the later ReconcileTurnActive
            // demotion (which only acts on a Streaming phase) has an effect.
            model.dispatchPane({ type: "StreamFlushObserved", addedCount: 1, at: Date.now() }, "system");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            expect(firstCheck).toBe(true);
            expect(secondCheck).toBe(false);
            dispose();
        });
    });

    // reagent P1 on PR #2338 (twenty-eighth re-review): a premature
    // per-round session_end can demote LOCAL turnPhase to idle while the
    // backend has NEVER confirmed idle (isBackendTurnConfirmedIdle stays
    // false — the same "never confirmed either way" state as a pane that
    // mounts mid-turn before its first live event). The live-read branch
    // must not trust that local "idle" read as safe unless the backend has
    // POSITIVELY confirmed it — otherwise finalizeLoginSuccess
    // (login.ts) calls its immediate forceControllerRefresh path and kills
    // a turn that is, in reality, still genuinely active.
    it("still reads true when local turnPhase demotes to idle but the backend has NEVER confirmed idle either way", async () => {
        let observedIsTurnActive: boolean | undefined;
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { isTurnActive: () => boolean }) => {
            // Simulates a premature session_end demoting local turnPhase to
            // idle DURING /login's own async work, before the backend has
            // ever confirmed idle.
            model.dispatchPane({ type: "ReconcileTurnActive", at: Date.now(), active: false }, "system");
            observedIsTurnActive = ctx.isTurnActive();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                // Never confirmed active NOR confirmed idle — the "never
                // confirmed either way" state.
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => false,
                backToPicker: async () => {},
            });

            // A turn is already genuinely in flight — wasAlreadyWorking=true,
            // so the live-read branch is exercised (not the frozen false one).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            model.dispatchPane({ type: "StreamFlushObserved", addedCount: 1, at: Date.now() }, "system");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            expect(observedIsTurnActive).toBe(true);
            dispose();
        });
    });
});

// Codex P1 on PR #2338 (thirteenth re-review): /login deferring its
// controller restart while a turn is active (ctx.deferControllerRefreshUntilIdle)
// is only safe if something actually runs that deferred restart once the
// turn ends — otherwise a persistent controller (which stays alive across
// MANY turns) is stranded on the stale credential forever, indistinguishable
// from the bug this whole mechanism exists to fix.
describe("useAgentCommands — flushPendingControllerRefresh", () => {
    const setup = () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        return model;
    };

    it("is a no-op when nothing was deferred", async () => {
        const model = setup();
        const forceControllerRefresh = vi.fn(async () => true);
        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            await commands.flushPendingControllerRefresh();

            expect(forceControllerRefresh).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("runs the deferred refresh exactly once, and clears the fast-fail guards only on success", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = setup();
        const forceControllerRefresh = vi.fn(async () => true);
        const notifyControllerHealthy = vi.fn();

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy,
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // Simulates /login succeeding mid-turn: it defers instead of
            // refreshing immediately.
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);
            expect(forceControllerRefresh).not.toHaveBeenCalled();

            // The turn ending is what should trigger the deferred refresh.
            await commands.flushPendingControllerRefresh();
            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            expect(notifyControllerHealthy).toHaveBeenCalledOnce();
            expect(paneSnapshot(BLOCK_ID)?.failure).toBeNull();

            // A second turn-end (or any later call) must not re-run it —
            // already consumed.
            await commands.flushPendingControllerRefresh();
            expect(forceControllerRefresh).toHaveBeenCalledOnce();

            dispose();
        });
    });

    it.each([
        ["a provider with a sign-in check", ["auth", "status"], true],
        ["a provider with none (Muse Code)", [], false],
    ])("a refreshed controller proves the login only for %s", async (_label, authCheckCommand, proves) => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = setup();
        const notifyControllerHealthy = vi.fn();
        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => ({ authCheckCommand }) as never,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy,
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);
            await commands.flushPendingControllerRefresh();
            expect(notifyControllerHealthy).toHaveBeenCalledWith(proves);
            dispose();
        });
    });

    // reagentx P1 on PR #2338 (thirty-fifth re-review): the success branch
    // dispatched an unconditional FailureCleared, which the reducer applies
    // regardless of data.code — so a deferred /login refresh succeeding
    // would silently wipe an UNRELATED live failure (e.g. rate_limited)
    // that arrived on this pane while the refresh was still deferred,
    // even though that unrelated problem was never actually resolved.
    it("does NOT clear an unrelated LIVE non-auth failure when the deferred refresh succeeds", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = setup();
        const forceControllerRefresh = vi.fn(async () => true);
        const notifyControllerHealthy = vi.fn();
        const rateLimited: AgentFailure = { code: "rate_limited", title: "Rate limited", detail: "429", retryable: true };

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy,
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // An UNRELATED failure arrives live while the refresh is still
            // deferred — mirrors useAgentFailure.ts's own AgentFailure
            // subscription firing independently of this /login attempt.
            model.dispatchPane({ type: "FailureObserved", failure: rateLimited, at: Date.now() }, "system");

            await commands.flushPendingControllerRefresh();
            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            expect(notifyControllerHealthy).toHaveBeenCalledOnce();
            expect(paneSnapshot(BLOCK_ID)?.failure?.data).toEqual(rateLimited);
            dispose();
        });
    });

    it("does NOT clear the fast-fail guards when the deferred refresh itself fails", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = setup();
        const forceControllerRefresh = vi.fn(async () => false);
        const notifyControllerHealthy = vi.fn();

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy,
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);
            await commands.flushPendingControllerRefresh();

            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            expect(notifyControllerHealthy).not.toHaveBeenCalled();

            // reagent P1 on PR #2338 (twenty-sixth re-review): asserting
            // notifyControllerHealthy wasn't called is not enough —
            // forceControllerRefresh's own failure path never sets
            // canRetry()/loginWaiting()/state.failure either, so nothing
            // else was left blocking unless flushPendingControllerRefresh
            // itself re-arms controllerRefreshPendingUntilIdle on failure.
            // A subsequent fresh idle send must still be BLOCKED (held),
            // not delivered to the still-stale controller.
            await commands.sendMessage("fresh after failed refresh", /* wasAlreadyWorking */ false);
            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(commands.hasHeldMessages()).toBe(true);
            // The retry this send triggered also failed (mock always
            // returns false) — called a second time.
            expect(forceControllerRefresh).toHaveBeenCalledTimes(2);
            dispose();
        });
    });

    // codex P2 on PR #2338 (twenty-seventh re-review): re-arming
    // controllerRefreshPendingUntilIdle on failure isn't enough on its
    // own — nothing re-checks a plain closure variable just because it
    // changed. The turn-just-ended edge and the reactive turnIdle effect
    // that triggered THIS attempt have already fired; without a scheduled
    // retry, a held message would sit indefinitely unless the user
    // happens to send another message or a new turn starts.
    it("automatically retries a failed deferred refresh after a delay, with no external trigger", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        // Fails on the first attempt, succeeds on the automatic retry.
        let attempt = 0;
        const forceControllerRefresh = vi.fn(async () => {
            attempt += 1;
            return attempt >= 2;
        });
        const notifyControllerHealthy = vi.fn();

        vi.useFakeTimers();
        try {
            await createRoot(async (dispose) => {
                const commands = useAgentCommands({
                    blockId: BLOCK_ID,
                    model,
                    block: () => undefined,
                    provider: () => undefined,
                    documentNodes: () => [],
                    log: () => {},
                    setAuthUrl: () => {},
                    canRetry: () => false,
                    loginWaiting: () => false,
                    setAuthNotice: () => {},
                    notifyControllerHealthy,
                    forceControllerRefresh,
                    beginRecoveryFlow: () => {},
                    endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                    isBackendTurnActive: () => false,
                    isBackendTurnConfirmedIdle: () => true,
                    backToPicker: async () => {},
                });

                model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
                await commands.sendMessage("/login", /* wasAlreadyWorking */ true);
                await commands.flushPendingControllerRefresh();

                expect(forceControllerRefresh).toHaveBeenCalledOnce();
                expect(notifyControllerHealthy).not.toHaveBeenCalled();

                // No external trigger — just time passing.
                await vi.advanceTimersByTimeAsync(5000);

                expect(forceControllerRefresh).toHaveBeenCalledTimes(2);
                expect(notifyControllerHealthy).toHaveBeenCalledOnce();
                dispose();
            });
        } finally {
            vi.useRealTimers();
        }
    });

    // codex P2 on PR #2338 (thirty-fourth re-review): onCleanup only runs
    // ONCE, at dispose time. If a forceControllerRefresh() RPC is still in
    // flight when the pane disposes, no retry timer exists yet for
    // onCleanup to clear. Without isDisposed, a failure resolving AFTER
    // disposal would schedule a brand-new timer with nothing left to ever
    // clean it up.
    it("does not schedule a retry if the pane disposes while the deferred refresh's own RPC is still in flight", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        let resolveRefresh: ((v: boolean) => void) | undefined;
        const forceControllerRefresh = vi.fn(
            () => new Promise<boolean>((resolve) => { resolveRefresh = resolve; }),
        );

        vi.useFakeTimers();
        try {
            let disposeFn: (() => void) | undefined;
            let flushPromise: Promise<boolean> | undefined;
            await createRoot(async (dispose) => {
                disposeFn = dispose;
                const commands = useAgentCommands({
                    blockId: BLOCK_ID,
                    model,
                    block: () => undefined,
                    provider: () => undefined,
                    documentNodes: () => [],
                    log: () => {},
                    setAuthUrl: () => {},
                    canRetry: () => false,
                    loginWaiting: () => false,
                    setAuthNotice: () => {},
                    notifyControllerHealthy: () => {},
                    forceControllerRefresh,
                    beginRecoveryFlow: () => {},
                    endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                    isBackendTurnActive: () => false,
                    isBackendTurnConfirmedIdle: () => true,
                    backToPicker: async () => {},
                });

                model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
                await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

                // Kick off the flush — its own RPC is still unresolved.
                flushPromise = commands.flushPendingControllerRefresh();
            });

            // Dispose WHILE the RPC is still in flight — onCleanup runs now,
            // with no retry timer yet to clear.
            disposeFn?.();

            // The RPC now resolves as a FAILURE, after disposal.
            resolveRefresh?.(false);
            await flushPromise;

            // No retry may be scheduled — advancing well past the retry
            // delay must not trigger a second forceControllerRefresh call.
            await vi.advanceTimersByTimeAsync(10000);
            expect(forceControllerRefresh).toHaveBeenCalledOnce();
        } finally {
            vi.useRealTimers();
        }
    });
});

// Codex P1 on PR #2338 (fifteenth re-review): /login succeeding mid-turn
// (deferring its controller restart) and flushHeldMessages draining the
// "send now" queue are triggered by the SAME turn-just-ended moment via
// TWO independent signals (a live controllerstatus event calling
// flushPendingControllerRefresh vs. a reactive turnPhaseAtom effect calling
// flushHeldMessages) — either can fire first, and neither originally
// awaited the other. A held message could reach AgentInputCommand while
// ControllerResyncCommand was still stopping/replacing the controller.
describe("useAgentCommands — flushHeldMessages serializes behind a pending/in-flight controller refresh", () => {
    it("does not send a held message until the deferred controller refresh (triggered by a DIFFERENT, concurrent caller) actually completes", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        let resolveRefresh: (() => void) | undefined;
        const forceControllerRefresh = vi.fn(
            () => new Promise<boolean>((resolve) => { resolveRefresh = () => resolve(true); }),
        );

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A second message got held behind the same active turn — its
            // authWasKnownBadAtQueueTime is false (auth was fine when it
            // was queued), so deliverToBackend's guard is bypassed for it
            // (initiatesTurn=false) once flushed.
            await commands.sendMessage("hi", /* wasAlreadyWorking */ true);
            expect(commands.hasHeldMessages()).toBe(true);

            // Simulates the turn ending: turnPhase actually transitions to
            // idle (flushHeldMessages' own internal refresh-await is gated
            // on this being live-idle — see the "does NOT run... mid-turn"
            // test below), the live controllerstatus path fires
            // flushPendingControllerRefresh WITHOUT awaiting it (mirrors
            // agent-view.tsx's trackTurnJustEnded), and the reactive
            // turnPhaseAtom effect independently calls flushHeldMessages
            // around the same moment.
            model.dispatchPane({ type: "StreamFlushObserved", addedCount: 1, at: Date.now() }, "system");
            model.dispatchPane({ type: "ReconcileTurnActive", at: Date.now(), active: false }, "system");
            const refreshPromise = commands.flushPendingControllerRefresh();
            const flushPromise = commands.flushHeldMessages();

            // The refresh RPC hasn't resolved yet — the held message must
            // not have been sent.
            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            expect(hub.agentInput).not.toHaveBeenCalled();

            resolveRefresh?.();
            await refreshPromise;
            await flushPromise;

            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "hi" }),
            );
            dispose();
        });
    });

    it("does NOT run the deferred refresh when flushHeldMessages is triggered mid-turn (e.g. a new-tool-call boundary or Esc-to-steer) — only once the pane is actually idle", async () => {
        // Codex P1 on PR #2338 (seventeenth re-review): flushHeldMessages
        // also runs at a mid-turn tool-call boundary (agent-view.tsx's
        // reactive effect fires on newToolCall || turnIdle, not turnIdle
        // alone) and from the Esc-to-steer handler — both while a turn can
        // still be genuinely active. Running the deferred refresh
        // unconditionally there would force-restart the controller
        // mid-turn, exactly what deferring it was meant to prevent.
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const forceControllerRefresh = vi.fn(async () => true);

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A second message is held behind the same active turn.
            await commands.sendMessage("hi", /* wasAlreadyWorking */ true);
            expect(commands.hasHeldMessages()).toBe(true);

            // Promote to Streaming — the pane is genuinely still working —
            // then flush as if triggered by a mid-turn tool-call boundary.
            model.dispatchPane({ type: "StreamFlushObserved", addedCount: 1, at: Date.now() }, "system");
            await commands.flushHeldMessages();

            expect(forceControllerRefresh).not.toHaveBeenCalled();
            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "hi" }),
            );

            // Now the turn genuinely ends — a later flush (or the
            // reactive-effect trigger it mirrors) must run the deferred
            // refresh.
            model.dispatchPane({ type: "ReconcileTurnActive", at: Date.now(), active: false }, "system");
            await commands.flushPendingControllerRefresh();

            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            dispose();
        });
    });

    // Codex P1 on PR #2338 (twenty-second re-review): flushHeldMessages's own
    // internal flushPendingControllerRefresh() call no-ops (without clearing
    // the flag) when the backend hasn't positively confirmed idle yet —
    // exactly the premature-session_end divergence that gate exists for. The
    // OLD behavior proceeded to drain the queue regardless, delivering
    // straight to a controller that might still hold the stale pre-refresh
    // credential.
    it("does NOT drain the held queue while local turnPhase reads idle but the backend hasn't confirmed idle yet — drains later once the refresh actually completes", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const forceControllerRefresh = vi.fn(async () => true);
        let backendConfirmedIdle = false;

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => backendConfirmedIdle,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A second message is held behind the same active turn.
            await commands.sendMessage("hi", /* wasAlreadyWorking */ true);
            expect(commands.hasHeldMessages()).toBe(true);

            // Local turnPhase reaches idle, but the backend has NOT
            // positively confirmed idle (the premature session_end
            // divergence) — flushHeldMessages must not drain yet.
            model.dispatchPane({ type: "StreamFlushObserved", addedCount: 1, at: Date.now() }, "system");
            model.dispatchPane({ type: "ReconcileTurnActive", at: Date.now(), active: false }, "system");
            await commands.flushHeldMessages();

            expect(forceControllerRefresh).not.toHaveBeenCalled();
            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(commands.hasHeldMessages()).toBe(true);

            // The backend now positively confirms idle — a later trigger
            // completes the refresh, which must itself drain the queue it
            // left stranded. The drain it triggers is fire-and-forget
            // (flushPendingControllerRefresh's callers must not block on a
            // full queue drain), so give its internal chain a tick to run.
            backendConfirmedIdle = true;
            await commands.flushPendingControllerRefresh();
            await new Promise((resolve) => setTimeout(resolve, 0));

            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "hi" }),
            );
            expect(commands.hasHeldMessages()).toBe(false);
            dispose();
        });
    });
});

// reagent P1 on PR #2338 (seventeenth re-review): a turn can end via the
// independent session_end -> TurnEnd stream path (useTurnLifecycle.ts's
// finalizeTurn), which is NOT synchronized with the controllerstatus event
// stream that drives the deferred-refresh flush elsewhere. A fresh idle
// send landing right after that TurnEnd but before the lagging
// controllerstatus event would otherwise pass every guard (they're all
// already clear) and reach AgentInputCommand while the deferred
// ControllerResyncCommand still hasn't run.
describe("useAgentCommands — idle sendMessage runs the deferred controller refresh before AgentInputCommand", () => {
    it("awaits a pending/in-flight deferred refresh before delivering a fresh idle send", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        let resolveRefresh: (() => void) | undefined;
        const forceControllerRefresh = vi.fn(
            () => new Promise<boolean>((resolve) => { resolveRefresh = () => resolve(true); }),
        );

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);
            expect(forceControllerRefresh).not.toHaveBeenCalled();

            // A fresh message is sent as a genuinely idle send — the exact
            // TurnEnd-raced-ahead-of-controllerstatus scenario.
            const sendPromise = commands.sendMessage("fresh message", /* wasAlreadyWorking */ false);

            // The refresh RPC hasn't resolved yet — AgentInputCommand must
            // not have fired.
            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            expect(hub.agentInput).not.toHaveBeenCalled();

            resolveRefresh?.();
            await sendPromise;

            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "fresh message" }),
            );
            dispose();
        });
    });

    it("does NOT reject the send on a stale authFailureToPreserve snapshot when the deferred refresh it just ran resolved it (reagent P1 on PR #2338, eighteenth re-review)", async () => {
        // authFailureToPreserve is captured by the CALLER (handleSendMessage
        // in agent-view.tsx) before TurnStart — and before sendMessage ever
        // runs flushPendingControllerRefresh. If that refresh (deferred by
        // an earlier /login success) resolves successfully here, it proves
        // the controller is now confirmed on the fresh credential — the
        // caller's already-captured "there was a live auth failure" snapshot
        // is now stale and must not be trusted to reject this send.
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const forceControllerRefresh = vi.fn(async () => true);

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A fresh idle send captures a (now-stale-by-the-time-it-matters)
            // live auth failure — mirrors handleSendMessage's own capture
            // right before dispatching TurnStart.
            const staleAuthFailure: AgentFailure = { code: "auth", title: "Not logged in", detail: "401", retryable: true };
            await commands.sendMessage("fresh message", /* wasAlreadyWorking */ false, asPane(staleAuthFailure));

            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            // Must NOT have been fast-failed on the stale snapshot.
            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "fresh message" }),
            );
            expect(paneSnapshot(BLOCK_ID)?.failure).toBeNull();
            dispose();
        });
    });

    // Codex P1 on PR #2338 (twenty-second re-review): flushPendingControllerRefresh
    // returns `false` for two different reasons — "nothing was ever deferred"
    // (safe to send) and "a refresh IS deferred but isBackendTurnConfirmedIdle()
    // isn't true yet, so it deliberately left the flag pending" (NOT safe —
    // the controller may still hold the stale pre-refresh credential). The
    // idle-send path must distinguish these and hold the message in the
    // latter case instead of delivering straight through.
    it("holds (does not deliver) a fresh idle send while a deferred refresh is still blocked on backend idle confirmation, then delivers it once the refresh completes", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const forceControllerRefresh = vi.fn(async () => true);
        let backendConfirmedIdle = false;

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => backendConfirmedIdle,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A fresh idle send arrives — local turnPhase reads idle (the
            // premature session_end scenario), but the backend hasn't
            // positively confirmed idle yet. Must NOT reach AgentInputCommand.
            await commands.sendMessage("fresh message", /* wasAlreadyWorking */ false);
            expect(forceControllerRefresh).not.toHaveBeenCalled();
            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(commands.hasHeldMessages()).toBe(true);

            // The backend now positively confirms idle — a later trigger
            // (mirroring trackTurnJustEnded's edge) flushes the refresh,
            // which must itself drain the message it stranded.
            backendConfirmedIdle = true;
            await commands.flushPendingControllerRefresh();

            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "fresh message" }),
            );
            expect(commands.hasHeldMessages()).toBe(false);
            dispose();
        });
    });

    // reagentx P1 on PR #2338 (twenty-third re-review): when THIS fresh
    // idle send is the one that resolves a pending deferred refresh,
    // flushPendingControllerRefresh's success path fires flushHeldMessages()
    // in the background to drain any PRE-EXISTING held items — but the
    // caller (sendMessage) used to fall straight through to its own direct
    // deliverToBackend call without waiting for that drain, so the two
    // AgentInputCommand deliveries could interleave with no ordering
    // guarantee, violating the file's documented FIFO submission-order
    // invariant.
    it("delivers a pre-existing held message before this fresh send's own message when THIS send is the one that resolves the deferred refresh (FIFO order)", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const forceControllerRefresh = vi.fn(async () => true);

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // An OLDER message gets held behind the same active turn.
            await commands.sendMessage("old message", /* wasAlreadyWorking */ true);
            expect(commands.hasHeldMessages()).toBe(true);

            // The turn ends; local turnPhase reaches idle.
            model.dispatchPane({ type: "StreamFlushObserved", addedCount: 1, at: Date.now() }, "system");
            model.dispatchPane({ type: "ReconcileTurnActive", at: Date.now(), active: false }, "system");

            // A fresh idle send arrives and is itself the call that resolves
            // the deferred refresh (isBackendTurnConfirmedIdle is true).
            await commands.sendMessage("new message", /* wasAlreadyWorking */ false);

            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            expect(commands.hasHeldMessages()).toBe(false);
            expect(hub.agentInput).toHaveBeenCalledTimes(2);
            // FIFO: the pre-existing held message must be delivered BEFORE
            // this send's own message, not interleaved/reordered.
            expect(hub.agentInput.mock.calls[0][1]).toEqual(
                expect.objectContaining({ message: "old message" }),
            );
            expect(hub.agentInput.mock.calls[1][1]).toEqual(
                expect.objectContaining({ message: "new message" }),
            );
            dispose();
        });
    });

    // codex P2 on PR #2338 (twenty-third re-review): a message held because
    // its deferred refresh was still blocked (not the busy-path hold, which
    // never has its live failure cleared by TurnStart) must carry its
    // captured authFailureToPreserve — otherwise a SUBSEQUENT FAILED
    // deferred refresh (leaving the controller on the still-bad credential)
    // is invisible to flushHeldMessages: authWasKnownBadAtQueueTime is false
    // (a mid-turn auth failure never sets canRetry/loginWaiting) and the
    // live check finds nothing (TurnStart already cleared it at queue time).
    it("rejects a held message (queued while a deferred refresh was blocked) whose captured authFailureToPreserve predates a since-FAILED refresh, and restores its banner", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        // The deferred refresh itself FAILS.
        const forceControllerRefresh = vi.fn(async () => false);
        let backendConfirmedIdle = false;

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => backendConfirmedIdle,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A fresh idle send captures a live auth failure right before
            // TurnStart clears it — mirrors handleSendMessage's own
            // capture. The refresh is still blocked, so this gets held.
            const capturedFailure: AgentFailure = { code: "auth", title: "Not logged in", detail: "401", retryable: true };
            await commands.sendMessage("fresh message", /* wasAlreadyWorking */ false, asPane(capturedFailure));
            expect(commands.hasHeldMessages()).toBe(true);
            expect(hub.agentInput).not.toHaveBeenCalled();

            // The backend confirms idle — the deferred refresh runs but
            // FAILS. flushPendingControllerRefresh's own auto-drain only
            // fires on SUCCESS, so — mirroring agent-view.tsx's reactive
            // turnIdle effect, which independently calls flushHeldMessages()
            // whenever hasHeldMessages() is true regardless of the refresh
            // outcome — a separate flushHeldMessages() call is what
            // actually rejects the now-known-bad item in production.
            backendConfirmedIdle = true;
            await commands.flushPendingControllerRefresh();
            await commands.flushHeldMessages();

            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            // Must NOT have been delivered to the still-bad controller.
            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(commands.hasHeldMessages()).toBe(false);
            // The recovery banner must be restored, not silently dropped.
            expect(paneSnapshot(BLOCK_ID)?.failure?.data.code).toBe("auth");
            dispose();
        });
    });

    // reagentx/codex P1 on PR #2338 (thirty-sixth re-review): the mirror
    // image of the test above — when the SAME deferred refresh instead
    // SUCCEEDS, the held item's captured authFailureToPreserve snapshot is
    // now stale (state.failure was the SAME single "auth" slot the refresh's
    // own success path just cleared) and must not reject the now-good
    // message or resurrect the banner it captured.
    it("does NOT reject a held message (queued while a deferred refresh was blocked) whose captured authFailureToPreserve predates a since-SUCCEEDED refresh, and does not resurrect its banner", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        // The deferred refresh SUCCEEDS this time.
        const forceControllerRefresh = vi.fn(async () => true);
        let backendConfirmedIdle = false;

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => backendConfirmedIdle,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A fresh idle send captures a live auth failure right before
            // TurnStart clears it — mirrors handleSendMessage's own
            // capture. The refresh is still blocked, so this gets held.
            const capturedFailure: AgentFailure = { code: "auth", title: "Not logged in", detail: "401", retryable: true };
            await commands.sendMessage("fresh message", /* wasAlreadyWorking */ false, asPane(capturedFailure));
            expect(commands.hasHeldMessages()).toBe(true);
            expect(hub.agentInput).not.toHaveBeenCalled();

            // The backend confirms idle — the deferred refresh runs and
            // SUCCEEDS, which should drain and deliver the held item.
            backendConfirmedIdle = true;
            await commands.flushPendingControllerRefresh();
            await new Promise((resolve) => setTimeout(resolve, 0));

            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            // Must have been delivered — the refresh that just succeeded
            // fixed exactly the credential this item was held on.
            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "fresh message" }),
            );
            expect(commands.hasHeldMessages()).toBe(false);
            // The banner must NOT be resurrected over a credential that was
            // just fixed.
            expect(paneSnapshot(BLOCK_ID)?.failure).toBeNull();
            dispose();
        });
    });

    // reagentx/codex P1 on PR #2338 (thirty-sixth re-review): an idle-send
    // hold (the branch gated on controllerRefreshPendingUntilIdle) has an
    // OPTIMISTIC TurnStart already dispatched by handleSendMessage before
    // sendMessage ever ran (wasAlreadyWorking is false there) — unlike the
    // busy-path hold, which never dispatches TurnStart. When such an item is
    // later REJECTED (not delivered), that optimistic TurnStart must be
    // rolled back or the pane is stuck in Submitting/"Working…" forever even
    // though no message ever reached the backend.
    it("rolls back the optimistic TurnStart when rejecting an idle-held message, so the pane returns to Idle", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        // The deferred refresh itself FAILS — the held item is rejected.
        const forceControllerRefresh = vi.fn(async () => false);
        let backendConfirmedIdle = false;

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => backendConfirmedIdle,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A fresh idle send captures a live auth failure right before
            // TurnStart clears it — mirrors handleSendMessage's own
            // capture (and its own optimistic TurnStart dispatch, already
            // in effect from the /login turn above). The refresh is still
            // blocked, so this gets held via the idle-send push, which is
            // the ONLY push site that sets initiatedTurnOptimistically:
            // true.
            const capturedFailure: AgentFailure = { code: "auth", title: "Not logged in", detail: "401", retryable: true };
            await commands.sendMessage("fresh message", /* wasAlreadyWorking */ false, asPane(capturedFailure));
            expect(commands.hasHeldMessages()).toBe(true);
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).not.toBe("Idle");

            // The backend confirms idle — the deferred refresh runs but
            // FAILS, so a separate flushHeldMessages() rejects the item
            // (its captured "auth" failure keeps it known-bad).
            backendConfirmedIdle = true;
            await commands.flushPendingControllerRefresh();
            await commands.flushHeldMessages();

            expect(hub.agentInput).not.toHaveBeenCalled();
            expect(commands.hasHeldMessages()).toBe(false);
            // The pane must not be stuck in Submitting/"Working…" forever —
            // no message ever reached the backend for this optimistic turn.
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            dispose();
        });
    });

    // reagent P2 on PR #2338 (twenty-ninth re-review): flushHeldMessages's
    // rejection path restores authFailureToPreserve into the failure
    // banner, but recallLatestHeld (the ArrowUp un-queue path) popped the
    // item and returned it to the composer WITHOUT that same restoration —
    // a message held because it captured a live auth failure at queue
    // time silently lost its recovery banner on recall, with nothing left
    // to bring it back.
    it("restores the failure banner when recalling (ArrowUp) a held message that captured a live auth failure at queue time", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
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

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A fresh idle send captures a live auth failure right before
            // TurnStart clears it. The refresh is still blocked, so this
            // gets held.
            const capturedFailure: AgentFailure = { code: "auth", title: "Not logged in", detail: "401", retryable: true };
            await commands.sendMessage("held message", /* wasAlreadyWorking */ false, asPane(capturedFailure));
            expect(commands.hasHeldMessages()).toBe(true);

            // The user presses ArrowUp to recall the message un-sent —
            // BEFORE any flush ever runs.
            const recalled = commands.recallLatestHeld();

            expect(recalled?.text).toBe("held message");
            expect(commands.hasHeldMessages()).toBe(false);
            // The recovery banner must be restored, not silently dropped.
            expect(paneSnapshot(BLOCK_ID)?.failure?.data.code).toBe("auth");
            dispose();
        });
    });

    // AgentMux's own held message (the start-up document) is not the person's: ArrowUp skips it, so it is never
    // put in the composer and sent again as theirs.
    it("recalls the latest message the person typed and leaves a held system message alone", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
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
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", true);
            const capturedFailure: AgentFailure = { code: "auth", title: "Not logged in", detail: "401", retryable: true };
            await commands.sendMessage("# Session Context", false, asPane(capturedFailure), [], true);
            await commands.sendMessage("typed by the person", false, asPane(capturedFailure));
            expect(commands.recallLatestHeld()?.text).toBe("typed by the person");
            expect(commands.hasHeldMessages()).toBe(true);
            expect(commands.recallLatestHeld()).toBeNull();
            expect(commands.hasHeldMessages()).toBe(true);
            dispose();
        });
    });

    // reagentx P1 on PR #2338 (thirty-seventh re-review): recallLatestHeld
    // never rolled back the OPTIMISTIC TurnStart handleSendMessage already
    // dispatched for an idle-send hold, unlike flushHeldMessages's own
    // rejection path (fixed in this PR's prior commit) — recalling such an
    // item left the pane stuck in Submitting/"Working…" forever, since
    // PendingMessageRejected only ever touches the pending list, not
    // turnPhase.
    it("rolls back the optimistic TurnStart when recalling (ArrowUp) an idle-held message, so the pane returns to Idle", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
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

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A fresh idle send captures a live auth failure right before
            // TurnStart clears it — this is the idle-send push site, the
            // ONLY one that sets initiatedTurnOptimistically: true. The
            // refresh is still blocked, so this gets held.
            const capturedFailure: AgentFailure = { code: "auth", title: "Not logged in", detail: "401", retryable: true };
            await commands.sendMessage("held message", /* wasAlreadyWorking */ false, asPane(capturedFailure));
            expect(commands.hasHeldMessages()).toBe(true);
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).not.toBe("Idle");

            // The user presses ArrowUp to recall the message un-sent —
            // BEFORE any flush ever runs.
            const recalled = commands.recallLatestHeld();

            expect(recalled?.text).toBe("held message");
            expect(commands.hasHeldMessages()).toBe(false);
            // The pane must not be stuck in Submitting/"Working…" forever —
            // no message ever reached the backend for this optimistic turn.
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            dispose();
        });
    });

    // reagentx P1 on PR #2338 (thirty-eighth re-review): flushHeldMessages
    // hardcoded initiatesTurn=false when DELIVERING a held item, even when
    // item.initiatedTurnOptimistically is true (the idle-send hold, which
    // has a REAL optimistic TurnStart already dispatched by
    // handleSendMessage). If that item's AgentInputCommand RPC then fails,
    // deliverToBackend's own catch block only dispatches TurnStartFailed
    // `if (initiatesTurn)` — so the pane was stuck in Submitting/
    // "Working…" forever, with no expiry timer either (armExpiry is also
    // false for every flushed item).
    it("rolls back the optimistic TurnStart when an idle-held message's flush RPC fails", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        let backendConfirmedIdle = false;

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => backendConfirmedIdle,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // A fresh idle send is held — no captured failure, so once the
            // refresh below succeeds, flushHeldMessages will attempt to
            // DELIVER (not reject) this item. This is the idle-send push
            // site, the ONLY one that sets initiatedTurnOptimistically:
            // true.
            await commands.sendMessage("fresh message", /* wasAlreadyWorking */ false);
            expect(commands.hasHeldMessages()).toBe(true);
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).not.toBe("Idle");

            // The backend confirms idle — the deferred refresh succeeds,
            // so flushHeldMessages attempts delivery, but the RPC itself
            // fails (a transient send failure, unrelated to auth).
            hub.agentInput.mockRejectedValueOnce(new Error("transient send failure"));
            backendConfirmedIdle = true;
            await commands.flushPendingControllerRefresh();
            await commands.flushHeldMessages();

            expect(hub.agentInput).toHaveBeenCalledOnce();
            expect(commands.hasHeldMessages()).toBe(false);
            // The pane must not be stuck in Submitting/"Working…" forever —
            // the RPC failed, but this item's own optimistic turn must
            // still be rolled back.
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");
            dispose();
        });
    });
});

// Codex P1 on PR #2338 (nineteenth re-review): a premature per-round
// session_end can transiently demote the frontend's own turnPhase to
// "Done" even while the backend controller genuinely still reports
// turn_active: true (the same divergence useControllerStatusEvents.ts's
// didTurnJustEnd is deliberately independent of turnPhase to avoid).
// isTurnActive() must trust the authoritative backend signal, not just
// turnPhase, or /login's deferred-refresh check would force-restart a
// controller that's still genuinely working.
describe("useAgentCommands — isTurnActive() trusts the authoritative backend signal over a possibly-stale turnPhase", () => {
    it("reads true when isBackendTurnActive() says active even though turnPhase currently reads Idle", async () => {
        let observedIsTurnActive: boolean | undefined;
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { isTurnActive: () => boolean }) => {
            observedIsTurnActive = ctx.isTurnActive();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                // The backend controller is still genuinely running a turn.
                isBackendTurnActive: () => true,
                isBackendTurnConfirmedIdle: () => false,
                backToPicker: async () => {},
            });

            // Simulates the premature per-round session_end: turnPhase
            // transitions all the way back to Idle even though the turn
            // (per isBackendTurnActive above) never actually ended.
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            model.dispatchPane({ type: "StreamFlushObserved", addedCount: 1, at: Date.now() }, "system");
            model.dispatchPane({ type: "ReconcileTurnActive", at: Date.now(), active: false }, "system");
            expect(paneSnapshot(BLOCK_ID)?.turnPhase.kind).toBe("Idle");

            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            expect(observedIsTurnActive).toBe(true);
            dispose();
        });
    });

    it("reads true when isBackendTurnActive() says active even for the FROZEN wasAlreadyWorking===false branch (codex P1 on PR #2338, twentieth re-review)", async () => {
        // A premature per-round session_end can ALSO make handleSendMessage
        // itself capture wasAlreadyWorking === false (turnPhase already
        // read Done/Idle at capture time) even though the backend was
        // never actually idle — not just corrupt a later live read (the
        // scenario the previous test covers). Freezing false for this
        // branch is still correct for its OWN reason (an optimistic
        // TurnStart corrupting a LIVE read), but isBackendTurnActive()
        // can't suffer that corruption — it's fed only by real backend
        // events — so it must still be consulted even when
        // wasAlreadyWorking itself is false.
        let observedIsTurnActive: boolean | undefined;
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { isTurnActive: () => boolean }) => {
            observedIsTurnActive = ctx.isTurnActive();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => true,
                isBackendTurnConfirmedIdle: () => false,
                backToPicker: async () => {},
            });

            // handleSendMessage captured wasAlreadyWorking=false (turnPhase
            // already showed idle at that moment).
            await commands.sendMessage("/login", /* wasAlreadyWorking */ false);

            expect(observedIsTurnActive).toBe(true);
            dispose();
        });
    });
});

// Codex P1 on PR #2338 (twentieth re-review): a refresh can be correctly
// deferred while a turn is active, then get FLUSHED before an authoritative
// turn_active: false arrives — a premature frontend Done/Idle transition
// triggers either the held-message flush or a fresh idle send, both of
// which call flushPendingControllerRefresh based on turnPhase-derived
// state. Checking isBackendTurnActive() centrally, inside
// flushPendingControllerRefresh itself, closes this for every caller at
// once instead of requiring each one to re-derive it.
describe("useAgentCommands — flushPendingControllerRefresh leaves the flag pending while the backend is still active", () => {
    it("does NOT run the refresh (and does not consume the pending flag) while isBackendTurnActive() is still true", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const forceControllerRefresh = vi.fn(async () => true);
        let backendActive = true;

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => backendActive,
                isBackendTurnConfirmedIdle: () => !backendActive,
                backToPicker: async () => {},
            });

            // /login succeeds mid-turn (defers instead of refreshing now).
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            // Attempt to flush while the backend still confirms activity —
            // e.g. triggered by a premature frontend Done/Idle transition.
            await commands.flushPendingControllerRefresh();
            expect(forceControllerRefresh).not.toHaveBeenCalled();

            // The flag must still be pending — a LATER, genuine idle
            // confirmation must still be able to run it.
            backendActive = false;
            await commands.flushPendingControllerRefresh();
            expect(forceControllerRefresh).toHaveBeenCalledOnce();
            dispose();
        });
    });

    // reagent P1 on PR #2338 (twenty-first re-review): isBackendTurnActive()
    // is `wasTurnActive === true` — for a pane that mounts mid-turn, before
    // the first live controllerstatus event arrives, that reads `false` even
    // though the backend is NOT confirmed idle either (wasTurnActive is
    // still `undefined`). flushPendingControllerRefresh's destructive
    // force-restart must lean on POSITIVE idle confirmation
    // (isBackendTurnConfirmedIdle), not merely the absence of a positive
    // active signal — otherwise this unconfirmed state would incorrectly
    // flush and could kill a genuinely-active turn.
    it("does NOT run the refresh while the backend state is UNCONFIRMED — isBackendTurnActive() false does not imply isBackendTurnConfirmedIdle()", async () => {
        hub.dispatchSlashCommand.mockImplementation(async (_msg: string, _registry: unknown, ctx: { deferControllerRefreshUntilIdle: () => void }) => {
            ctx.deferControllerRefreshUntilIdle();
            return { kind: "handled" };
        });
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const forceControllerRefresh = vi.fn(async () => true);

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                // Neither confirmed active nor confirmed idle — the
                // mount-mid-turn-before-first-event state.
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => false,
                backToPicker: async () => {},
            });

            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/login", /* wasAlreadyWorking */ true);

            await commands.flushPendingControllerRefresh();
            expect(forceControllerRefresh).not.toHaveBeenCalled();
            dispose();
        });
    });
});

/**
 * The pre-turn `cmd:args` rebuild must obey the container rule.
 *
 * This is the fourth place the persistent-vs-one-shot rule was inlined
 * (reagent P1 on PR #2867) and by far the most damaging: it runs before EVERY
 * send, so it rewrote `--input-format stream-json` into `cmd:args` on every
 * single turn — re-breaking a container agent no matter what launch time had
 * chosen. `launch-args.ts` owns the rule now; these pin that this path uses it.
 */
describe("useAgentCommands — pre-turn cmd:args honours agentMode, not just controllerType", () => {
    const claudeProvider = {
        id: "claude",
        controllerType: "persistent",
        launchArgs: ["-p", "--output-format", "stream-json", "--verbose"],
        persistentLaunchArgs: [
            "--input-format", "stream-json",
            "--output-format", "stream-json",
            "--verbose",
        ],
    } as any;

    /** Run one send with the given block meta and return the persisted cmd:args. */
    const argsWrittenForMeta = async (meta: Record<string, unknown>): Promise<string[]> => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        let written: string[] = [];
        hub.setMeta.mockImplementation(async (_c: unknown, req: any) => {
            if (req?.meta?.["cmd:args"]) written = req.meta["cmd:args"];
        });
        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => ({ meta }) as any,
                provider: () => claudeProvider,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("hello", false);
            dispose();
        });
        unregisterPane(BLOCK_ID);
        return written;
    };

    const argsWrittenFor = (agentMode: string | undefined): Promise<string[]> =>
        argsWrittenForMeta({ agentMode });

    /** The whole point: this is the flag that killed every container agent. */
    it("never writes --input-format for a container agent", async () => {
        expect(await argsWrittenFor("container")).not.toContain("--input-format");
    });

    it("writes the one-shot -p for a container agent", async () => {
        expect(await argsWrittenFor("container")).toContain("-p");
    });

    /** A host agent is unchanged — it really does speak JSON envelopes. */
    it("still writes --input-format for a host agent", async () => {
        expect(await argsWrittenFor("host")).toContain("--input-format");
    });

    /** Blocks predating the agentMode meta key must keep host behaviour. */
    it("treats a block with no agentMode as a host agent", async () => {
        expect(await argsWrittenFor(undefined)).toContain("--input-format");
    });

    /** #2872: this rebuild runs before EVERY send and derives its base from the
     *  provider catalog, so the agent's own provider_flags — appended by the
     *  launch path, which the catalog knows nothing about — were dropped on the
     *  first send and never came back, for host agents as much as container
     *  ones. */
    it("reapplies the agent's provider_flags on every send", async () => {
        const args = await argsWrittenForMeta({
            agentMode: "host",
            "agent:provider_flags": "--my-flag 7",
        });
        expect(args).toContain("--my-flag");
        expect(args[args.indexOf("--my-flag") + 1]).toBe("7");
    });

    /** …and must not resurrect the one-shot launch intent alongside them.
     *  `--fork-session` forks the session being resumed; reapplying it every
     *  turn would fork again on each one. */
    it("does NOT reapply --fork-session", async () => {
        const args = await argsWrittenForMeta({
            agentMode: "host",
            "agent:provider_flags": "--my-flag",
        });
        expect(args).not.toContain("--fork-session");
    });

    /** A pane launched before the meta key existed must still send. */
    it("sends normally when provider_flags meta is absent", async () => {
        const args = await argsWrittenForMeta({ agentMode: "host" });
        expect(args).toContain("--input-format");
        expect(args.some((a) => a.startsWith("--my"))).toBe(false);
    });
});

describe("useAgentCommands — turnAttempted survives the guard's re-dispatch (codex + manoz P1 on PR #2951)", () => {
    // The preserve path captures the failure BEFORE TurnStart clears it, then
    // re-dispatches it when the send is rejected. It used to capture only the
    // inner AgentFailure, so `turnAttempted` — which lives on the PaneFailure
    // wrapper — was discarded structurally and the reducer's `?? true` default
    // silently flipped it. For a pre-launch row that means:
    //   "Log in" -> "Login Again", accent active -> error, and worst,
    //   relogin() gets retryAfterLogin:true, resending an old message on an
    //   agent that never ran a turn.
    // This drives the REAL guard path (TurnStart -> checkAuthGuard ->
    // re-dispatch) rather than stubbing the failure, which is why the other
    // tests in this file could not catch it.
    const preLaunchAuth: AgentFailure = {
        code: "auth", title: "Not signed in", detail: "", retryable: true,
    };

    // Same shape as the sibling describe's helper — redeclared because that one
    // is scoped to its own block.
    const opts = (model: ReturnType<typeof registerPane>) => ({
        blockId: BLOCK_ID,
        model,
        block: () => undefined,
        provider: () => undefined,
        documentNodes: () => [],
        log: () => {},
        setAuthUrl: () => {},
        canRetry: () => false,
        loginWaiting: () => false,
        setAuthNotice: () => {},
        notifyControllerHealthy: () => {},
        forceControllerRefresh: async () => true,
        beginRecoveryFlow: () => {},
        endRecoveryFlow: () => {},
        isCancelled: () => false,
        resetCancelled: () => {},
        isBackendTurnActive: () => false,
        isBackendTurnConfirmedIdle: () => true,
        backToPicker: async () => {},
    });

    it("preserves turnAttempted:false through a rejected send (pre-launch row stays 'Log in')", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands(opts(model));
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            // Exactly what agent-view's handleSendMessage captures for the
            // synthetic pre-launch row.
            await commands.sendMessage("u there", false, asPane(preLaunchAuth, /* turnAttempted */ false));

            expect(hub.agentInput).not.toHaveBeenCalled();
            const restored = paneSnapshot(BLOCK_ID)?.failure;
            expect(restored?.data).toEqual(preLaunchAuth);
            // The regression: this read `true` before the fix.
            expect(restored?.turnAttempted).toBe(false);
            dispose();
        });
    });

    it("still restores turnAttempted:true for a real, turn-following auth failure", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands(opts(model));
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("u there", false, asPane(preLaunchAuth, /* turnAttempted */ true));

            expect(paneSnapshot(BLOCK_ID)?.failure?.turnAttempted).toBe(true);
            dispose();
        });
    });
});

/**
 * §2.3a (2026-09-17): a turn that is still `Streaming` ONLY because work has
 * been accepted as backgrounded must not hold a newly-typed message.
 *
 * The indicator already goes dark in that state (working-indicator.ts), which
 * promises the user an immediate answer. Before this, the send path still took
 * the HOLD branch — `wasAlreadyWorking` reads the raw turn phase — so the
 * message sat in the "send now" queue waiting for a tool-call boundary that, for
 * a turn whose only remaining work is a detached dev server, may never arrive.
 * The indicator and the gate disagreed, which is the exact bug class
 * working-indicator.ts exists to prevent (see that module's §3.1 history).
 */
describe("useAgentCommands — §2.3a: background-only turns don't hold messages", () => {
    const streamingWithBackgroundTask = (model: AgentPaneModel, modelEndedTurn = true) => {
        model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
        // Submitting -> Streaming; the carve-out is Streaming-only by design.
        model.dispatchPane({ type: "StreamFlushObserved", addedCount: 1, at: Date.now() }, "system");
        model.dispatchPane({ type: "AttachedTaskObserved", at: Date.now() }, "system");
        // The carve-out applies only once the model has ended its turn; before
        // that it is still working (the ring-flicker retro, 2026-09-30).
        if (modelEndedTurn) model.dispatchPane({ type: "ModelEndedTurn" }, "system");
    };

    it("flushes immediately when nothing else is blocking", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            hub.agentInput.mockResolvedValue(undefined);
            streamingWithBackgroundTask(model);
            hub.agentInput.mockClear();

            await commands.sendMessage("typed while only a dev server runs", true);

            expect(commands.hasHeldMessages()).toBe(false);
            expect(hub.agentInput).toHaveBeenCalledTimes(1);
            dispose();
        });
    });

    it("still holds while the model is generating, even with background work attached", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            hub.agentInput.mockResolvedValue(undefined);
            streamingWithBackgroundTask(model, false);
            hub.agentInput.mockClear();

            await commands.sendMessage("typed while the model is mid-reply", true);

            expect(commands.hasHeldMessages()).toBe(true);
            expect(hub.agentInput).not.toHaveBeenCalled();
            dispose();
        });
    });

    // ReAgent P1 on PR #3340. The first cut of this flush called
    // turnHeldOnlyByBackgroundWork directly, which omits the compacting /
    // reconnecting terms paneBusyForInput ORs in on top of the turn check. A
    // compaction running during an otherwise-backgrounded turn therefore kept
    // the indicator correctly lit while the send path flushed anyway — the same
    // indicator/gate divergence, in a new place, and made reproducible by this
    // very eager-flush in exactly the case (no other tool activity) where
    // compaction is the only thing running.
    it("still holds while a compaction is in flight, even with nothing else blocking", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                documentNodes: () => [],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            hub.agentInput.mockResolvedValue(undefined);
            streamingWithBackgroundTask(model);
            model.dispatchPane(
                { type: "CompactionStarted", trigger: "auto", at: Date.now() },
                "system",
            );
            expect(paneSnapshot(BLOCK_ID)?.compacting).not.toBeNull();
            hub.agentInput.mockClear();

            await commands.sendMessage("typed mid-compaction", true);

            expect(commands.hasHeldMessages()).toBe(true);
            expect(hub.agentInput).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("still holds when a genuine second tool call is running", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = useAgentCommands({
                blockId: BLOCK_ID,
                model,
                block: () => undefined,
                provider: () => undefined,
                // A second, genuinely-foreground tool call is mid-flight. The
                // turn is NOT held open only by the background task, so the
                // ordinary hold-until-the-next-boundary behaviour must stand.
                documentNodes: () =>
                    [{ type: "tool", status: "running" }] as unknown as DocumentNode[],
                log: () => {},
                setAuthUrl: () => {},
                canRetry: () => false,
                loginWaiting: () => false,
                setAuthNotice: () => {},
                notifyControllerHealthy: () => {},
                forceControllerRefresh: async () => true,
                beginRecoveryFlow: () => {},
                endRecoveryFlow: () => {},
                isCancelled: () => false,
                resetCancelled: () => {},
                isBackendTurnActive: () => false,
                isBackendTurnConfirmedIdle: () => true,
                backToPicker: async () => {},
            });

            hub.agentInput.mockResolvedValue(undefined);
            streamingWithBackgroundTask(model);
            hub.agentInput.mockClear();

            await commands.sendMessage("typed while a real tool call runs", true);

            expect(commands.hasHeldMessages()).toBe(true);
            expect(hub.agentInput).not.toHaveBeenCalled();
            dispose();
        });
    });
});

// reagentx P1 on PR #3440: a second `/btw` asked while the overlay from a
// prior ask is still mounted does not unmount/remount BtwOverlay — Show
// never sees btwOverlay() go through a falsy value between two truthy
// asks, so the same component instance (and its local answer/done/error
// signals) carries over. Fixed by giving each ask a unique askId the
// overlay resets its local state on, matched here by asserting askId
// changes across two overlapping asks and that a resolution correctly
// targets its OWN ask, not a same-text earlier one still in flight.
describe("useAgentCommands — /btw overlay askId (reagentx P1 on PR #3440)", () => {
    const BTW_BLOCK_ID = "block-btw-askid";

    afterEach(() => {
        unregisterPane(BTW_BLOCK_ID);
    });

    function makeCommands(
        model: AgentPaneModel,
        askSideQuestion: (question: string) => Promise<{ requestId: string }>,
    ) {
        return useAgentCommands({
            blockId: BTW_BLOCK_ID,
            model,
            block: () => undefined,
            provider: () => undefined,
            documentNodes: () => [],
            log: () => {},
            setAuthUrl: () => {},
            canRetry: () => false,
            loginWaiting: () => false,
            setAuthNotice: () => {},
            notifyControllerHealthy: () => {},
            forceControllerRefresh: async () => true,
            beginRecoveryFlow: () => {},
            endRecoveryFlow: () => {},
            isCancelled: () => false,
            resetCancelled: () => {},
            isBackendTurnActive: () => false,
            isBackendTurnConfirmedIdle: () => true,
            backToPicker: async () => {},
            askSideQuestion,
        });
    }

    it("mints a distinct askId for a second ask, even with identical question text", async () => {
        const model = registerPane(BTW_BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            const commands = makeCommands(model, async () => ({ requestId: "r1" }));

            await commands.askSideQuestion("same text");
            const firstAskId = commands.btwOverlay()?.askId;
            expect(firstAskId).toBeDefined();

            await commands.askSideQuestion("same text");
            const secondAskId = commands.btwOverlay()?.askId;

            expect(secondAskId).toBeDefined();
            expect(secondAskId).not.toBe(firstAskId);
            dispose();
        });
    });

    it("a slow first ask's resolution does not clobber a second, faster ask's overlay state", async () => {
        const model = registerPane(BTW_BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");

        await createRoot(async (dispose) => {
            let resolveFirst: (v: { requestId: string }) => void;
            const firstPending = new Promise<{ requestId: string }>((res) => {
                resolveFirst = res;
            });
            let callCount = 0;
            const commands = makeCommands(model, (question) => {
                callCount += 1;
                // First call hangs until resolved manually below; every
                // later call (the second, overlapping ask) resolves
                // immediately — reproduces "ask again before the first
                // ask's RPC round-trip has returned".
                return callCount === 1 ? firstPending : Promise.resolve({ requestId: `r-${question}` });
            });

            const firstAsk = commands.askSideQuestion("first question");
            // The first ask's overlay is open, requestId still null (RPC in flight).
            expect(commands.btwOverlay()?.question).toBe("first question");
            expect(commands.btwOverlay()?.requestId).toBeNull();

            await commands.askSideQuestion("second question");
            expect(commands.btwOverlay()?.question).toBe("second question");
            expect(commands.btwOverlay()?.requestId).toBe("r-second question");
            const secondAskId = commands.btwOverlay()?.askId;

            // The first ask's RPC finally resolves — its stale `then` must
            // NOT overwrite the second ask's now-current overlay state.
            resolveFirst!({ requestId: "r-first question" });
            await firstAsk;

            expect(commands.btwOverlay()?.question).toBe("second question");
            expect(commands.btwOverlay()?.requestId).toBe("r-second question");
            expect(commands.btwOverlay()?.askId).toBe(secondAskId);
            dispose();
        });
    });
});

describe("sendMessage with image attachments (SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26)", () => {
    const refs = [{ id: "a".repeat(64), name: "shot.png" }];
    const commandsFor = (model: ReturnType<typeof registerPane>) =>
        useAgentCommands({
            blockId: BLOCK_ID,
            model,
            block: () => undefined,
            provider: () => undefined,
            documentNodes: () => [],
            log: () => {},
            setAuthUrl: () => {},
            canRetry: () => false,
            loginWaiting: () => false,
            setAuthNotice: () => {},
            notifyControllerHealthy: () => {},
            forceControllerRefresh: async () => true,
            beginRecoveryFlow: () => {},
            endRecoveryFlow: () => {},
            isCancelled: () => false,
            resetCancelled: () => {},
            isBackendTurnActive: () => false,
            isBackendTurnConfirmedIdle: () => true,
            backToPicker: async () => {},
        });

    it("carries the images to AgentInputCommand and onto the pending entry", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            hub.agentInput.mockClear();
            hub.agentInput.mockResolvedValueOnce(undefined);
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("look", false, null, refs);
            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "look", attachments: refs }),
            );
            const pending = paneSnapshot(BLOCK_ID)?.pending ?? [];
            expect(pending.find((p) => p.text === "look")?.attachments).toEqual(refs);
            dispose();
        });
    });

    it("tells srv a message the pane sends on AgentMux's behalf is not the person's, and says nothing otherwise", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            hub.agentInput.mockClear();
            hub.agentInput.mockResolvedValue(undefined);
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("# Session Context", false, null, [], true);
            await commands.sendMessage("what is a session?");
            const sent = hub.agentInput.mock.calls.map((c) => c[1] as { message: string; system?: boolean });
            expect(sent.find((m) => m.message === "# Session Context")?.system).toBe(true);
            expect(sent.find((m) => m.message === "what is a session?")).not.toHaveProperty("system");
            dispose();
        });
    });

    it("never treats a message with images as a slash command", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            hub.agentInput.mockClear();
            hub.dispatchSlashCommand.mockClear();
            hub.agentInput.mockResolvedValueOnce(undefined);
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("/help me read this", false, null, refs);
            expect(hub.dispatchSlashCommand).not.toHaveBeenCalled();
            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "/help me read this", attachments: refs }),
            );
            dispose();
        });
    });

    it("keeps a held message's images until it is flushed", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            hub.agentInput.mockResolvedValueOnce(undefined);
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("first", false);
            await commands.sendMessage("with images", true, null, refs);
            expect(commands.hasHeldMessages()).toBe(true);
            hub.agentInput.mockClear();
            hub.agentInput.mockResolvedValueOnce(undefined);
            await commands.flushHeldMessages();
            expect(hub.agentInput).toHaveBeenCalledWith(
                expect.anything(),
                expect.objectContaining({ message: "with images", attachments: refs }),
            );
            dispose();
        });
    });

    it("keeps a message queued mid-turn on the pending list with its images", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            hub.agentInput.mockResolvedValueOnce(undefined);
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("first", false);
            await commands.sendMessage("with images", true, null, refs);
            const queued = (paneSnapshot(BLOCK_ID)?.pending ?? []).find((p) => p.text === "with images");
            expect(queued?.enqueuedWhileBusy).toBe(true);
            expect(queued?.attachments).toEqual(refs);
            dispose();
        });
    });

    it("hands a recalled (edited) queued message its images back, and sends nothing", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            hub.agentInput.mockResolvedValueOnce(undefined);
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("first", false);
            await commands.sendMessage("with images", true, null, refs);
            hub.agentInput.mockClear();
            expect(commands.recallLatestHeld()).toEqual({ text: "with images", attachments: refs });
            // Recalled: off the queue and off the pending list, and a later flush has nothing to send.
            expect((paneSnapshot(BLOCK_ID)?.pending ?? []).some((p) => p.text === "with images")).toBe(false);
            await commands.flushHeldMessages();
            expect(hub.agentInput).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("sends each queued message's own images, in order, when several are queued", async () => {
        const model = registerPane(BLOCK_ID, fullRegistration());
        model.dispatchPane({ type: "InitReady", at: Date.now() }, "system");
        model.dispatchPane({ type: "StreamSubscribe", at: Date.now() }, "system");
        const other = [{ id: "c".repeat(64), name: "other.png" }];
        await createRoot(async (dispose) => {
            const commands = commandsFor(model);
            hub.agentInput.mockResolvedValueOnce(undefined);
            model.dispatchPane({ type: "TurnStart", at: Date.now() }, "user");
            await commands.sendMessage("first", false);
            await commands.sendMessage("one", true, null, refs);
            await commands.sendMessage("two", true);
            await commands.sendMessage("three", true, null, other);
            hub.agentInput.mockClear();
            hub.agentInput.mockResolvedValue(undefined);
            await commands.flushHeldMessages();
            const sent = hub.agentInput.mock.calls.map((c) => c[1] as { message: string; attachments?: unknown });
            expect(sent.map((m) => m.message)).toEqual(["one", "two", "three"]);
            expect(sent[0].attachments).toEqual(refs);
            expect(sent[1]).not.toHaveProperty("attachments");
            expect(sent[2].attachments).toEqual(other);
            dispose();
        });
    });
});
