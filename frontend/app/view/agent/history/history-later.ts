// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where Next goes from the History reader's last loaded message, and where it hands over to the conversation: the
 * reader's next page, the conversation archived after the one shown, the current one from its start, and, when the
 * person came here by Up, the conversation's own tab as soon as that holds the message. So the way forward has the same
 * messages as the way back, none skipped and none shown twice.
 */

import type { DocumentNode } from "@/app/agent-model/types";
import { personMessages } from "@/app/agent-model/jump-to-message";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { untrack } from "solid-js";
import { watchForLeaving } from "../hooks/leaving";
import type { LaterMessages } from "../hooks/usePersonMessageJump";
import { whenDone } from "../hooks/walk-back";
import type { MessageJumpControls } from "../message-jump-bridge";
import { HISTORY_PAGE, type HistoryReader } from "./history-reader-state";

interface LaterSource {
    s: HistoryReader;
    /** The jump controls of the conversation's own tab, while the person came from there and it is still open. */
    conversation: () => MessageJumpControls | undefined;
    showConversation: () => void;
    land: (id: string) => void;
}

/** The zone archived after the one shown; null: the current conversation follows; undefined: not known. */
async function newerZone(s: HistoryReader): Promise<string | null | undefined> {
    const rows = (await RpcApi.AgentSessionListArchivesCommand(TabRpcClient, { definition_id: s.props.agentId!, limit: 100 })) ?? [];
    const oldestFirst = [...rows].sort((a, b) => a.archived_at_ms - b.archived_at_ms);
    const at = oldestFirst.findIndex((a) => a.archive_zoneid === untrack(s.archiveZone));
    // The list has a limit: one that is not in it has no known neighbour.
    return at < 0 ? undefined : (oldestFirst[at + 1]?.archive_zoneid ?? null);
}

/**
 * Loads what comes after the loaded lines. "there": it is shown already, here or in the conversation's tab, which then
 * goes `further` messages on by itself.
 */
async function loadLater(p: LaterSource, current: () => boolean, further: () => number): Promise<"loaded" | "replaced" | "there" | "end" | "failed"> {
    const { s } = p;
    const had = untrack(s.endLine);
    // A page is being read already, older or newer: another read would be turned away.
    await whenDone(s.loadingOlder);
    if (!current()) return "failed";
    if (untrack(s.endLine) > had) return "loaded";
    // What should be shown could not be read: that comes first, not what is after it.
    if (untrack(s.loadError) && s.accLines.length === 0) {
        const placesItself = await s.act.again(() => !current());
        if (untrack(s.loadError)) return "failed";
        return placesItself ? "there" : "replaced";
    }
    const end = untrack(s.endLine);
    // Written since the page was read. While the page itself is still being read, its own end is not known yet.
    if (end >= untrack(s.totalLines) && !untrack(s.loading)) {
        await s.act.recount();
        if (!current()) return "failed";
    }
    // A page that is followed holds all that is written: only its count goes on, not its end.
    if (untrack(s.mode) !== "live" && end < untrack(s.totalLines)) {
        await s.act.loadNewer();
        return untrack(s.endLine) > end ? "loaded" : "failed";
    }
    if (untrack(s.archiveZone) === null || !s.props.agentId) return "end";
    const zone = await newerZone(s);
    if (zone === undefined || !current()) return "failed";
    if (zone === null && p.conversation()?.takeOverStart(further())) {
        p.showConversation();
        return "there";
    }
    await s.act.loadStatic(HISTORY_PAGE, { stay: true, into: { zone, wanted: current } });
    return untrack(s.loadError) ? "failed" : "replaced";
}

export function historyLaterMessages(p: LaterSource): LaterMessages & { more: () => boolean } {
    const { s } = p;
    // Presses not used yet: one while a page is on its way is one message more.
    let wanted = 0;
    // Bumped by every start and stop: a walk that finds it changed is over.
    let run = 0;
    const stop = (): void => {
        run++;
        wanted = 0;
    };

    /** The conversation's tab has this message: Next goes on there, with the presses left. */
    const handOver = (message: DocumentNode): boolean => {
        if (untrack(s.archiveZone) !== null || !p.conversation()?.takeOver(message, wanted)) return false;
        p.showConversation();
        return true;
    };

    const walk = async (from: DocumentNode | undefined): Promise<void> => {
        const mine = ++run;
        const place = untrack(() => s.placeSeq);
        const current = (): boolean => !s.disposed && mine === run && place === s.placeSeq;
        let at = from?.id ?? null;
        while (wanted > 0) {
            const list = untrack(() => personMessages(s.docNodes()));
            const next = list[at === null ? 0 : list.findIndex((m) => m.id === at) + 1];
            if (next) {
                wanted--;
                if (handOver(next)) return;
                p.land(next.id);
                at = next.id;
                continue;
            }
            // Of the presses left, one lands on the first message of what comes.
            const got = await loadLater(p, current, () => wanted - 1).catch(() => "failed" as const);
            // A page that could not be read leaves the reader where it is: the next press asks again.
            if (!current() || got === "there" || got === "failed") return;
            if (got === "end") {
                const conversation = p.conversation();
                if (!conversation) return s.scrollToBottom?.("message-next");
                // Down from its newest message: its end.
                conversation.rest();
                conversation.next();
                return p.showConversation();
            }
            if (got === "replaced") at = null;
        }
    };

    return {
        stop,
        pages: () => untrack(s.mode) !== "live",
        more: () => !!p.conversation() || (s.mode() !== "live" && (s.archiveZone() !== null || s.endLine() < s.totalLines())),
        take: (at, next) => {
            if (wanted > 0) {
                wanted++;
                return true;
            }
            if (next) return handOver(next);
            // Following the current conversation to its end, on their own: the end is here.
            if (untrack(s.mode) === "live" && !p.conversation()) return false;
            wanted = 1;
            const root = s.rootEl;
            const unwatch = root && watchForLeaving(root, stop);
            const walked = walk(at);
            const mine = run;
            void walked.finally(() => {
                unwatch?.();
                if (mine === run) wanted = 0;
            });
            return true;
        },
    };
}
