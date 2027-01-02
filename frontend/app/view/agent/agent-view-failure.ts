// Copyright 2024, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * When an agent pane can't reach its model: the offline queue, the sign-in state, the account
 * binding, the failure row and the held messages. Split out of AgentPresentationView; the hooks
 * are called in the order they were there.
 */

import { workingFromPhase } from "@/app/store/agent-pane-state/types";
import { getBlockMetaKeyAtom } from "@/app/store/global";
import type { AgentViewModel } from "./agent-model";
import type { PaneFoundation } from "./agent-view-foundation";
import type { PaneLate } from "./agent-view-late";
import type { useSending } from "./agent-view-sending";
import type { useShownDocument } from "./agent-view-transcript";
import type { TurnAndLaunch } from "./agent-view-turn";
import { useAgentAccountBinding } from "./failure/useAgentAccountBinding";
import { sendRefused } from "./failure/refused-send";
import { useSignInFollowUps } from "./failure/useSignInFollowUps";
import { useAuthHealth, useSyntheticAuthRow } from "./failure/useAuthHealth";
import { useFailureRow } from "./failure/useFailureRow";
import { useHeldMessageDelivery } from "./hooks/useTurnReconciliation";
import { ownSendOf } from "./offline/own-send";
import { retryMessage, useOfflineInput } from "./offline/useOfflineInput";
import { createSpendCards } from "./spend-stopped";
import { useAgentUnavailable } from "./unavailable/useAgentUnavailable";
import { turnFailure } from "./failure/refused-message";

// The failure row's Retry: re-send the message that started the failed turn, with its attachments, when this window
// sent it, and ask the agent to go on otherwise (`retryMessage`; an older message is never sent again). With none (the
// agent failed on its first launch) relaunch the agent, rather than dismissing the row silently (spec §5.1).
function makeRetryLastTurn(p: {
    blockId: string;
    commands: ReturnType<typeof useSending>["commands"];
    getDocument: ReturnType<typeof useShownDocument>["getDocument"];
    startLaunchFlow: TurnAndLaunch["status"]["startLaunchFlow"];
    log: PaneFoundation["shell"]["log"];
}): () => void {
    return () => {
        // Refused, so never in the conversation: it goes first, as new.
        if (sendRefused(p.blockId, p.commands.sendWithState)) return;
        const last = retryMessage(p.getDocument(), ownSendOf(p.blockId));
        if (last) {
            // The conversation holds it from the first send: a retry delivers it again but adds no second copy.
            void p.commands.sendWithState(last.text, last.attachments, last.system, true);
        } else {
            p.log("agent", "Retry — no prior message to re-send; relaunching the agent");
            void p.startLaunchFlow();
        }
    };
}

export function useFailureHandling(p: {
    found: PaneFoundation;
    model: AgentViewModel;
    agentId: string;
    turn: TurnAndLaunch;
    sending: ReturnType<typeof useSending>;
    shown: ReturnType<typeof useShownDocument>;
    late: PaneLate;
}) {
    const { found, model, agentId, turn, late } = p;
    const { paneModel, provider } = found;
    const { log } = found.shell;
    const { status, loginStatus } = turn;
    const { commands } = p.sending;

    const retryLastTurn = makeRetryLastTurn({
        blockId: model.blockId,
        commands,
        getDocument: p.shown.getDocument,
        startLaunchFlow: status.startLaunchFlow,
        log,
    });
    late.retryLastTurn = retryLastTurn;
    // Input held while the model API is unreachable; a network-failed turn retried when it's back.
    const offline = useOfflineInput({
        blockId: model.blockId, paneModel, provider, agentId: () => agentId, send: commands.sendWithState, stop: commands.stopAgent,
    });
    late.isRetrying = () => offline.apiRetry() !== null;
    // Pre-launch auth failure -> the "Not signed in" failure row (failure/useAuthHealth.ts).
    useSyntheticAuthRow({ canRetry: status.canRetry, paneModel });

    // Bind/switch account for this agent (failure/useAccountBinding.ts).
    const account = useAgentAccountBinding({
        blockId: model.blockId, providerId: () => provider()?.id, bindExistingAccount: status.bindExistingAccount,
        signedOut: () => loginStatus() === "unauthenticated", onLogin: () => void status.relogin({ retryAfterLogin: turnFailure(paneModel.state.failure)?.turnAttempted ?? false }),
        // "Sign in again" restarts the controller on success: disabled while the pane works. paneBusy
        // alone goes dark for a turn held only by background work, whose controller is still live.
        busy: () => p.sending.paneBusy() || workingFromPhase(paneModel.state.turnPhase),
    });

    // Declaring auth healthy, and the auto-unblock after a bind from anywhere (failure/useAuthHealth.ts).
    const { declareAuthHealthy } = useAuthHealth({
        blockId: model.blockId,
        agentDefinitionId: () => getBlockMetaKeyAtom(model.blockId, "agentId")() as string | undefined,
        paneModel,
        status,
        account,
    });
    late.declareAuthHealthy = declareAuthHealthy;

    // A refused message given back, and a sign-in made from outside (failure/useSignInFollowUps.ts).
    useSignInFollowUps({ blockId: model.blockId, paneModel, loginStatus, status, declareAuthHealthy });

    // The failure row and its actions: per-class buttons and a bounded auto-retry ladder for transient
    // throttling (SPEC_AGENT_FAILURE_RECOVERY_UI_2026_06_16).
    const failureUI = useFailureRow({ model, paneModel, status, account, offline, retryLastTurn, send: commands.sendWithState, log });

    // The one "agent can't run" panel (SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12.md): it reads the
    // failure record and its verdict, srv's runtime row, the account, the spend card, the API's
    // reachability and the held messages, and owns the old surfaces' jobs in one place.
    const spend = createSpendCards(() => found.block()?.meta);
    const unavailable = useAgentUnavailable({
        blockId: model.blockId,
        agentId,
        provider: () => found.provider(),
        providerId: () => found.provider()?.id,
        paneModel,
        block: found.block,
        status,
        signedOut: () => loginStatus() === "unauthenticated",
        account,
        offline,
        spendStopped: spend.stopped,
        verdict: () => failureUI.verdict(),
        retryLastTurn,
        // Retry now on a tracked network failure goes through the same guarded recovery as the
        // failure row's Retry (offline/failed-turn.ts), not a bare re-send.
        recovery: offline.recovery,
        onStop: commands.stopRetrying,
        log,
    });

    // Held "send now" messages go out at the next tool call or turn end
    // (hooks/useTurnReconciliation.ts).
    useHeldMessageDelivery({
        blockId: model.blockId,
        paneModel,
        hasHeldMessages: commands.hasHeldMessages,
        flushHeldMessages: commands.flushHeldMessages,
        flushPendingControllerRefresh: commands.flushPendingControllerRefresh,
    });

    return { offline, account, failureUI, spend, unavailable };
}
