// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shut down an agent from My agents or its pane's menu: the one act that ends it
 * (SPEC_CLOSING_PARKS_AGENTS_SHUTDOWN_IS_EXPLICIT §4.4). Closing a pane, tab or window
 * only detaches it.
 *
 * srv does the work (`AgentShutdownCommand`, the same teardown as `/shutdown`).
 * It asks first only when something would be lost or left: a turn in progress, work the agent
 * has claimed, cron jobs that target it, or programs it runs in the background, which the person
 * can keep. An idle agent shuts down on one click, since its conversation is kept.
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
import { shutDownKeepingTyped } from "./keeping-typed";
import { keptProgramsActions } from "./kept-programs";

/** What srv says a shutdown would end (`self_quit::ShutdownPreview`). */
export type ShutdownPreview = {
    working: boolean;
    claims: number;
    crons_targeting: string[];
    /** The programs it runs in the background, by name; absent when that isn't known. */
    programs?: string[];
};

/** Whether there is, or may be, something in the background that the person can keep. */
export function hasPrograms(p: ShutdownPreview): boolean {
    return p.programs == null || p.programs.length > 0;
}

/** Whether the shutdown asks first. */
export function needsConfirm(p: ShutdownPreview): boolean {
    return p.working || p.claims > 0 || p.crons_targeting.length > 0 || !!p.programs?.length;
}

/** The confirm's title and what ends, named. */
export function shutdownConfirmText(name: string, p: ShutdownPreview): { title: string; description: string } {
    const parts: string[] = [];
    if (p.working) parts.push(t("shutDownAgent.midTurn"));
    if (p.claims > 0) parts.push(t("shutDownAgent.claims", { count: p.claims }));
    if (p.crons_targeting.length > 0) {
        parts.push(t("shutDownAgent.crons", { count: p.crons_targeting.length, jobs: p.crons_targeting.join(", ") }));
    }
    if (p.programs?.length) parts.push(t("shutDownAgent.programs", { count: p.programs.length }));
    parts.push(t("shutDownAgent.conversationKept"));
    return { title: t("shutDownAgent.confirmTitle", { name }), description: parts.join(" ") };
}

/** `stopBackground` is the person's answer in the box, undefined when there was nothing to ask about. */
async function shutDown(blockId: string, name: string, stopBackground?: boolean): Promise<void> {
    beginShutdownLog(blockId);
    try {
        const summary = await shutDownKeepingTyped(
            blockId,
            async () => (await RpcApi.AgentShutdownCommand(TabRpcClient, { blockid: blockId, stop_background: stopBackground })) as QuitSummary
        );
        if (summary?.status === "already_quitting") return;
        // The agent's block stays with the programs that go on, and can be opened again.
        if (summary?.kept_programs?.length) endShutdownLog(blockId);
        pushNotification({
            icon: "fa-power-off",
            title: t("shutDownAgent.done", { name: summary?.agent || name }),
            message: quitNoticeMessage(summary),
            timestamp: new Date().toISOString(),
            type: "info",
            expiration: Date.now() + (summary?.crons_targeting?.length || summary?.kept_programs?.length ? 15_000 : 6_000),
            history: false,
            actions: keptProgramsActions(blockId, summary),
            // Fleet can be opened at any time: nothing is lost when the button goes.
            expiresWithActions: true,
        });
    } catch (e) {
        endShutdownLog(blockId);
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
        await shutDown(blockId, name);
        return;
    }
    // Nobody waits on it: the person asked for the shutdown a moment ago.
    openPaneModal(
        askIn,
        ShutdownConfirm,
        {
            ...shutdownConfirmText(name, preview),
            asksAboutPrograms: hasPrograms(preview),
            onConfirm: (stopBackground?: boolean) => void shutDown(blockId, name, stopBackground),
        },
        { source: "shutdown", waits: false, operatorOnly: false }
    );
}
