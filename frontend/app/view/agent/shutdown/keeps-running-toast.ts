// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The "keeps running without a pane" toast and what its Shutdown button does (task #2520). The toast is one
 * notification that changes in place, under one id, as the shutdown goes:
 *
 *   keeps running  [Open] [Shutdown]
 *     -> (something would be lost)  "Shut down Quen?"  [Shutdown] [Keep running]   asked in the toast, no modal
 *     -> "Shutting down Quen…"  (no buttons, no expiry while it works; "2 of 3 done" for several)
 *     -> "Quen was shut down"  (expires as any toast)  |  "Couldn't shut down Quen" with the reason  [Retry]
 *
 * What the agent runs in the background goes on, as with the box of the other question left unticked: the toast has no
 * box, so its question says so.
 *
 * Shutdown is the person's own click, so it takes the path their Shut down elsewhere takes
 * (`AgentShutdownPreviewCommand` / `AgentShutdownCommand`, shut-down-agent.ts) with no agent-stop countdown. An agent
 * that was opened again, or is already stopped, by the time of the click is told so instead of failing.
 */

import { t as tr } from "@/app/i18n/i18n";
import { errorDetail } from "@/app/notification/toast-debug";
import { TOAST_COUNTDOWN_MS } from "@/app/notification/toast-live";
import { setNotificationAction } from "@/app/notification/usenotification";
import { isParkedMeta } from "@/app/store/agent-parked";
import { openAgentInActiveTab, sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { pushNotification } from "@/app/store/flash-notifications";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import * as MOS from "@/store/mos";
import { quitNoticeDetails, quitNoticeMessage, type QuitSummary } from "../commands/global/quit";
import { keptProgramsActions } from "./kept-programs";
import { hasPrograms, needsConfirm, shutdownConfirmText, type ShutdownPreview } from "./shut-down-agent";
import {
    KEEPS_RUNNING_NOTE,
    keepsRunningTitle,
    notShutDownTitle,
    sentence,
    shutDownTitle,
    shuttingDownProgress,
    shuttingDownTitle,
} from "./keeps-running-text";

export type ParkedAgent = { agentId: string; name: string };

/** An agent the Shutdown goes to: still parked, with the block srv shuts it down by, and, once asked, whether it runs
 *  something in the background. */
type Target = ParkedAgent & { blockId: string; hasPrograms?: boolean };

/** How long a finished toast stays (a result with crons to look at stays longer, as the shut down notice does). */
const RESULT_MS = 6000;
const RESULT_WITH_CRONS_MS = 15_000;

const toastId = (agents: ParkedAgent[]) => `keeps-running:${agents.map((a) => a.agentId).join(",")}`;

type Face = Pick<NotificationType, "icon" | "title" | "message" | "type" | "expiration" | "expiresWithActions" | "actions" | "debug" | "history">;

/**
 * Put `face` on the agents' toast. A click on a toast action removes the toast right after its handler runs, so a
 * face raised by the handler itself is pushed after that, not before it.
 */
function show(agents: ParkedAgent[], face: Face): void {
    queueMicrotask(() => pushNotification({ id: toastId(agents), timestamp: new Date().toISOString(), ...face }));
}

/** A button of the toast: its handler is registered under a key of this toast. */
function button(agents: ParkedAgent[], name: string, label: string, run: () => void): NotificationActionType {
    const actionKey = `${toastId(agents)}:${name}`;
    setNotificationAction(actionKey, run);
    return { label, actionKey };
}

/** The agent's row as the window has it now. */
function rowOf(agentId: string) {
    return sharedAgentRuntime().rows().find((r) => r.agent_id === agentId);
}

/** The block's meta, loaded when this window does not have it (a closed pane's block is evicted from the cache in time). */
async function metaOf(blockId: string): Promise<Record<string, unknown> | undefined> {
    const oref = MOS.makeORef("block", blockId);
    return (MOS.getObjectValue<MuxObj>(oref) ?? (await MOS.reloadMuxObject<MuxObj>(oref)))?.meta;
}

/** What a click finds, as the window has it now: who can be shut down, and who cannot and why. */
async function sortOut(agents: ParkedAgent[]): Promise<{ targets: Target[]; left: string[] }> {
    const targets: Target[] = [];
    const left: string[] = [];
    for (const a of agents) {
        const row = rowOf(a.agentId);
        const meta = row?.block_id ? await metaOf(row.block_id).catch(() => undefined) : undefined;
        if (!row?.block_id || row.state === "stopped") left.push(tr("keepsRunning.alreadyStopped", { name: a.name }));
        else if (!isParkedMeta(meta)) left.push(tr("keepsRunning.openedAgain", { name: a.name }));
        else targets.push({ ...a, blockId: row.block_id });
    }
    return { targets, left };
}

async function previewOf(blockId: string): Promise<ShutdownPreview> {
    try {
        return (await RpcApi.AgentShutdownPreviewCommand(TabRpcClient, { blockid: blockId })) as ShutdownPreview;
    } catch {
        // No preview: ask, as if something were running.
        return { working: true, claims: 0, crons_targeting: [] };
    }
}

/** The toast while the shutdown works: no buttons, no expiry; several agents are counted as they finish. */
function working(all: ParkedAgent[], targets: Target[], finished: number): void {
    show(all, {
        icon: "fa-power-off",
        title: shuttingDownTitle(targets.map((t) => t.name)),
        message: targets.length > 1 ? shuttingDownProgress(finished, targets.length) : "",
        type: "info",
        history: false,
    });
}

/** One agent's leftovers from a quit, each sentence led by its name: `Ann: Stopped 1 shell.` */
function namedDetails(name: string, summary: QuitSummary): string[] {
    const details = quitNoticeDetails(summary);
    return details.length ? [`${name}: ${details.join(" ")}`] : [];
}

/** Shut down every target at once, counting them in the toast as each finishes, then say how it went. */
async function shutDown(all: ParkedAgent[], targets: Target[], left: string[]): Promise<void> {
    let finished = 0;
    working(all, targets, 0);
    const outcomes = await Promise.all(
        targets.map(async (t) => {
            try {
                const summary = (await RpcApi.AgentShutdownCommand(TabRpcClient, { blockid: t.blockId, stop_background: t.hasPrograms ? false : undefined })) as QuitSummary;
                return { target: t, summary };
            } catch (e) {
                return { target: t, error: e };
            } finally {
                finished += 1;
                if (targets.length > 1 && finished < targets.length) working(all, targets, finished);
            }
        })
    );
    const failed = outcomes.filter((o) => "error" in o);
    const answered = outcomes.filter((o) => "summary" in o);
    // A shutdown another request already began has not finished, and may still fail: it is not a result of this one.
    const underWay = answered.filter((o) => o.summary?.status === "already_quitting");
    const ok = answered.filter((o) => o.summary?.status !== "already_quitting");
    const underWayNote = underWay.length ? [tr("keepsRunning.underWay", { count: underWay.length, names: underWay.map((o) => o.target.name).join(", ") })] : [];
    if (failed.length === 0 && ok.length === 0) {
        show(all, { icon: "fa-power-off", title: tr("keepsRunning.alreadyShuttingDown"), message: [...underWayNote, ...left].join(" "), type: "info", expiration: Date.now() + RESULT_MS, history: false });
        return;
    }
    if (failed.length === 0) {
        const crons = ok.some((o) => (o.summary?.crons_targeting?.length ?? 0) > 0);
        const keeper = ok.find((o) => o.summary?.kept_programs?.length);
        // What each quit left behind (processes, containers, crons) is said for the agent it belongs to.
        const detail =
            ok.length === 1 && ok[0].summary
                ? quitNoticeMessage(ok[0].summary)
                : [tr("keepsRunning.conversationsKept"), ...ok.flatMap((o) => (o.summary ? namedDetails(o.target.name, o.summary) : []))].join(" ");
        show(all, {
            icon: "fa-power-off",
            title: shutDownTitle(ok.map((o) => o.target.name)),
            message: [detail, ...underWayNote, ...left].join(" "),
            type: "info",
            expiration: Date.now() + (crons || keeper ? RESULT_WITH_CRONS_MS : RESULT_MS),
            history: false,
            expiresWithActions: true,
            actions: keptProgramsActions(keeper?.target.blockId ?? "", keeper?.summary),
        });
        return;
    }
    const why = (o: (typeof failed)[number]) => `${o.target.name}: ${o.error instanceof Error ? o.error.message : String(o.error)}`;
    const retry = failed.map((o) => o.target);
    const first = failed[0];
    show(all, {
        icon: "fa-triangle-exclamation",
        title: notShutDownTitle(retry.map((t) => t.name), targets.length),
        message: [...failed.map((o) => sentence(why(o))), ...(ok.length ? [tr("keepsRunning.wereShutDown", { count: ok.length, names: ok.map((o) => o.target.name).join(", ") })] : []), ...underWayNote, ...left].join(" "),
        type: "error",
        actions: [button(all, "retry", tr("myAgentsList.retry"), () => void recheck(all, retry, left, ask))],
        debug: { blockId: first.target.blockId, agentName: first.target.name, code: "agent-shutdown", detail: { stopBackground: false, ...errorDetail(first.error) } },
    });
}

/** Ask in the toast when a shutdown would end a turn or lose claimed work, else go ahead. */
async function ask(all: ParkedAgent[], targets: Target[], left: string[]): Promise<void> {
    // The click removed the toast: say at once that it is working, until the question or the shutdown replaces it.
    working(all, targets, 0);
    const previews = await Promise.all(targets.map((t) => previewOf(t.blockId)));
    const risky = targets.map((t, i) => ({ t, p: previews[i] })).filter(({ p }) => needsConfirm(p));
    if (risky.length === 0) return shutDown(all, targets, left);
    const keeping = new Set(targets.filter((_, i) => hasPrograms(previews[i])).map((t) => t.agentId));
    const go = (all: ParkedAgent[], now: Target[], left: string[]) => shutDown(all, now.map((t) => ({ ...t, hasPrograms: keeping.has(t.agentId) })), left);
    const text = (name: string, p: ShutdownPreview) => [shutdownConfirmText(name, p).description, ...(p.programs?.length ? [tr("keepsRunning.programsGoOn")] : [])].join(" ");
    const lines = risky.map(({ t, p }) => (risky.length === 1 ? text(t.name, p) : `${t.name}: ${text(t.name, p)}`));
    show(all, {
        icon: "fa-power-off",
        title: targets.length === 1 ? shutdownConfirmText(targets[0].name, previews[0]).title : tr("shutDownAgent.confirmTitle", { name: targets.map((t) => t.name).join(", ") }),
        message: lines.join(" "),
        type: "warning",
        history: false,
        actions: [button(all, "confirm", tr("keepsRunning.shutdown"), () => void recheck(all, targets, left, go)), button(all, "keep", tr("workspaceStop.keep"), () => {})],
    });
}

/** Nothing is left to shut down: say so, with why. */
function nothingToDo(all: ParkedAgent[], left: string[]): void {
    show(all, {
        icon: "fa-power-off",
        title: left.length === 1 ? left[0] : tr("keepsRunning.nothingToDo"),
        message: left.length === 1 ? "" : left.join(" "),
        type: "info",
        expiration: Date.now() + RESULT_MS,
        history: false,
    });
}

/**
 * Look again at who is still parked, and go on with those. Every click that would end an agent starts here, not only
 * the first: the agent may have been opened again (My Agents, another window) since the toast showed its question
 * or its failure, and a visible agent must not be ended by a button meant for a parked one.
 */
async function recheck(all: ParkedAgent[], agents: ParkedAgent[], left: string[], go: (all: ParkedAgent[], targets: Target[], left: string[]) => Promise<void>): Promise<void> {
    // The click removed the toast: say at once that it is working.
    show(all, { icon: "fa-power-off", title: shuttingDownTitle(agents.map((a) => a.name)), message: "", type: "info", history: false });
    const now = await sortOut(agents);
    const rest = [...left, ...now.left];
    if (now.targets.length === 0) return nothingToDo(all, rest);
    return go(all, now.targets, rest);
}

/** The note after a close that parked these agents. The Open brings back the first one; Shutdown ends all of them. */
export function noteKeepsRunning(agents: ParkedAgent[]): void {
    if (agents.length === 0) return;
    const first = agents[0];
    const actionKey = `agent-parked-open:${first.agentId}`;
    setNotificationAction(actionKey, () => void openAgentInActiveTab({ agent_id: first.agentId, name: first.name }));
    pushNotification({
        id: toastId(agents),
        icon: "fa-circle-play",
        title: keepsRunningTitle(agents.map((a) => a.name)),
        message: KEEPS_RUNNING_NOTE,
        timestamp: new Date().toISOString(),
        type: "info",
        durableAction: { kind: "go-to-agent", agentId: first.agentId, name: first.name },
        // It closes itself after the countdown (the agent keeps running; My Agents lists it) and says when.
        countdown: TOAST_COUNTDOWN_MS,
        actions: [{ label: tr("myAgentsRow.open"), actionKey }, button(agents, "shutdown", tr("keepsRunning.shutdown"), () => void recheck(agents, agents, [], ask))],
    });
}
