// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * /shutdown (aliases /quit, /exit) — shut this agent down gracefully and close its own tab.
 * SPEC_AGENT_SELF_QUIT_2026_09_24.md §5; named by
 * SPEC_CLOSING_PARKS_AGENTS_SHUTDOWN_IS_EXPLICIT_2026_10_30.md §4.3: closing a pane, tab or
 * window keeps an agent running, so ending one has a name of its own.
 *
 * The server does the work (`AgentQuitCommand` → `sagas/self_quit.rs`):
 * releases the agent's work claims, stops the shells it started, shuts it
 * down gracefully and closes only its tab; sibling tabs keep running. The
 * conversation is kept, so reopening the agent resumes it.
 *
 * `/quit` and `/exit` are aliases so nothing that worked before breaks, and because Claude
 * Code users type them by habit; without them the text went to the model as a question. `/q` is deliberately NOT an alias:
 * a one-letter command that ends an agent is too easy to hit by accident.
 */

import { t } from "@/app/i18n/i18n";
import { knownSrvPlatform } from "@/app/store/srv-info";
import { keyForSystem } from "@/app/store/system-words";
import { pushNotification } from "@/app/store/flash-notifications";
import { shutDownKeepingTyped } from "@/app/view/agent/shutdown/keeping-typed";
import { beginShutdownLog, endShutdownLog } from "@/app/view/agent/shutdown/shutdown-log";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { SlashCommand, SlashResult } from "../types";

/** The server's answer (`sagas/self_quit.rs` `QuitSummary`). */
export type QuitSummary = {
    status: "quit" | "already_quitting";
    agent: string;
    released_claims: number;
    stopped_shells: number;
    crons_targeting: string[];
    /** Processes still running after the quit, as `name (pid N)`; absent from older servers. */
    survivors?: string[];
    /** Docker Compose containers from the agent's folder, left running; absent from older servers. */
    containers_left?: string[];
    /** Messages the person typed that nothing had run: how many are in the agent's message box, how many couldn't be
     *  saved there, and whether any had files that aren't in the box. Absent from older servers. */
    returned_typed?: number;
    unsaved_typed?: number;
    returned_files?: boolean;
    /** The programs that go on because the person kept them, by name; absent from older servers. */
    kept_programs?: string[];
};

/** The notice shown after the tab is gone (spec §5.3). */
export function quitNoticeMessage(s: QuitSummary): string {
    return [t("quitNotice.kept"), ...quitNoticeDetails(s)].join(" ");
}

/** What the quit left behind or did, as sentences: the part of the notice that differs per agent. */
export function quitNoticeDetails(s: QuitSummary): string[] {
    const parts: string[] = [];
    if (s.kept_programs?.length) parts.push(t("quitNotice.programs", { count: s.kept_programs.length }));
    if (s.returned_typed) parts.push(t("quitNotice.typedKept"));
    if (s.unsaved_typed) parts.push(t("quitNotice.typedUnsaved"));
    if (s.returned_files) parts.push(t("quitNotice.typedFiles"));
    if (s.released_claims > 0) parts.push(t("quitNotice.released", { count: s.released_claims }));
    if (s.stopped_shells > 0) parts.push(t("quitNotice.stopped", { count: s.stopped_shells }));
    if (s.survivors?.length) {
        // The processes are on the server's computer, so its own way of ending one is named.
        const advice = keyForSystem(knownSrvPlatform(), "quitNotice.survivors", {
            win32: "quitNotice.survivors.win32",
            darwin: "quitNotice.survivors.darwin",
            linux: "quitNotice.survivors.linux",
        });
        parts.push(t(advice, { count: s.survivors.length, list: s.survivors.join(", ") }));
    }
    if (s.containers_left?.length) {
        parts.push(t("quitNotice.containers", { count: s.containers_left.length, list: s.containers_left.join(", ") }));
    }
    if (s.crons_targeting.length > 0) {
        parts.push(t("quitNotice.crons", { count: s.crons_targeting.length, list: s.crons_targeting.join(", ") }));
    }
    return parts;
}

export const quitCommand: SlashCommand = {
    name: "shutdown",
    aliases: ["quit", "exit"],
    category: "session",
    get description() {
        return t("slashCmd.shutdown.description");
    },
    arg: { kind: "none" },
    availability: "any-agent",
    handler: async (ctx): Promise<SlashResult> => {
        // The pane shows what srv stops while it winds the agent down (§5.5).
        beginShutdownLog(ctx.blockId);
        let summary: QuitSummary;
        try {
            summary = await shutDownKeepingTyped(
                ctx.blockId,
                async () => (await RpcApi.AgentQuitCommand(TabRpcClient, { blockid: ctx.blockId })) as QuitSummary
            );
        } catch (e) {
            endShutdownLog(ctx.blockId);
            return { kind: "error", message: t("slashCmd.shutdown.failed", { error: e instanceof Error ? e.message : String(e) }) };
        }
        if (summary?.status === "already_quitting") {
            return { kind: "ok", message: t("slashCmd.shutdown.alreadyQuitting") };
        }
        pushNotification({
            icon: "fa-right-from-bracket",
            title: t("slashCmd.shutdown.title", { name: summary?.agent || t("deeplinks.views.agent") }),
            message: quitNoticeMessage(summary),
            timestamp: new Date().toISOString(),
            type: "info",
            expiration: Date.now() + (summary?.crons_targeting?.length ? 15_000 : 6_000),
            history: false,
        });
        return { kind: "ok" };
    },
};
