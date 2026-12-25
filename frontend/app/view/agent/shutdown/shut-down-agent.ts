// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shut down an agent from My agents or its pane's menu: the one act that ends it
 * (SPEC_CLOSING_PARKS_AGENTS_SHUTDOWN_IS_EXPLICIT §4.4). Closing a pane, tab or window
 * only detaches it.
 *
 * srv does the work (`AgentShutdownCommand`, the same teardown as `/shutdown`).
 * It asks first only when something would be lost: a turn in progress, work the agent
 * has claimed, or cron jobs that target it. An idle agent shuts down on one click, since
 * its conversation is kept.
 */

import { t } from "@/app/i18n/i18n";
import { errorDetail } from "@/app/notification/toast-debug";
import { pushNotification } from "@/app/store/flash-notifications";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { quitNoticeMessage, type QuitSummary } from "../commands/global/quit";
import { openPaneModal } from "@/app/store/pane-requests";
import { beginShutdownLog, endShutdownLog } from "./shutdown-log";
import { ShutdownConfirm } from "./shutdown-confirm";
import { putBackUnsent, saveUnsent, takeUnsentForShutdown, type ReturnedTyped } from "./return-unsent";

/** What srv says a shutdown would end (`self_quit::ShutdownPreview`). */
export type ShutdownPreview = { working: boolean; claims: number; crons_targeting: string[] };

/** Whether the shutdown asks first. */
export function needsConfirm(p: ShutdownPreview): boolean {
    return p.working || p.claims > 0 || p.crons_targeting.length > 0;
}

/** The confirm's title and what ends, named. */
export function shutdownConfirmText(name: string, p: ShutdownPreview): { title: string; description: string } {
    const parts: string[] = [];
    if (p.working) parts.push(t("shutDownAgent.midTurn"));
    if (p.claims > 0) parts.push(t("shutDownAgent.claims", { count: p.claims }));
    if (p.crons_targeting.length > 0) {
        parts.push(t("shutDownAgent.crons", { count: p.crons_targeting.length, jobs: p.crons_targeting.join(", ") }));
    }
    parts.push(t("shutDownAgent.conversationKept"));
    return { title: t("shutDownAgent.confirmTitle", { name }), description: parts.join(" ") };
}

/** srv's summary with what became of the pane's own unsent messages added to it. */
function withPaneMessages(summary: QuitSummary, mine: ReturnedTyped): QuitSummary {
    return {
        ...summary,
        returned_typed: (summary.returned_typed ?? 0) + mine.returned_typed,
        unsaved_typed: (summary.unsaved_typed ?? 0) + mine.unsaved_typed,
        returned_files: summary.returned_files || mine.returned_files,
    };
}

async function shutDown(blockId: string, name: string, stopBackground: boolean): Promise<void> {
    beginShutdownLog(blockId);
    const unsent = takeUnsentForShutdown(blockId);
    try {
        const summary = (await RpcApi.AgentShutdownCommand(TabRpcClient, { blockid: blockId, stop_background: stopBackground })) as QuitSummary;
        const mine = await saveUnsent(unsent);
        if (summary?.status === "already_quitting") return;
        pushNotification({
            icon: "fa-power-off",
            title: t("shutDownAgent.done", { name: summary?.agent || name }),
            message: quitNoticeMessage(withPaneMessages(summary, mine)),
            timestamp: new Date().toISOString(),
            type: "info",
            expiration: Date.now() + (summary?.crons_targeting?.length ? 15_000 : 6_000),
            history: false,
        });
    } catch (e) {
        endShutdownLog(blockId);
        await putBackUnsent(blockId, unsent);
        pushNotification({
            icon: "fa-triangle-exclamation",
            title: t("shutDownAgent.failed", { name }),
            message: e instanceof Error ? e.message : String(e),
            timestamp: new Date().toISOString(),
            type: "error",
            expiration: Date.now() + 8000,
            debug: { blockId, agentName: name, code: "agent-shutdown", detail: { stopBackground, ...errorDetail(e) } },
        });
    }
}

/**
 * Shut down the agent running in `blockId`, asking first when something would be lost. The question
 * covers only the pane the person acted in: the agent's own pane, or `askIn` when they acted from
 * another (My agents, in a picker pane).
 */
export async function requestShutdown(blockId: string, name: string, askIn: string = blockId): Promise<void> {
    let preview: ShutdownPreview;
    try {
        preview = (await RpcApi.AgentShutdownPreviewCommand(TabRpcClient, { blockid: blockId })) as ShutdownPreview;
    } catch {
        // No preview: ask, as if something were running.
        preview = { working: true, claims: 0, crons_targeting: [] };
    }
    if (!needsConfirm(preview)) {
        await shutDown(blockId, name, false);
        return;
    }
    // Nobody waits on it: the person asked for the shutdown a moment ago.
    openPaneModal(
        askIn,
        ShutdownConfirm,
        {
            ...shutdownConfirmText(name, preview),
            onConfirm: (stopBackground: boolean) => void shutDown(blockId, name, stopBackground),
        },
        { source: "shutdown", waits: false, operatorOnly: false }
    );
}
