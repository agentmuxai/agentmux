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
import { batch, untrack } from "solid-js";
import type { MessageJumpControls } from "../message-jump-bridge";
import { HISTORY_PAGE, type HistoryReader } from "./history-reader-state";

/** What Next does past what the jump can step to. */
export interface LaterMessages {
    /** Whether it takes the step from `at` over; `next` is the loaded message after it, if there is one. */
    take: (at: DocumentNode | undefined, next: DocumentNode | undefined) => boolean;
}

export function historyLaterMessages(p: {
    s: HistoryReader;
    /** The jump controls of the conversation's own tab, while the person came from there and it is still open. */
    conversation: () => MessageJumpControls | undefined;
    showConversation: () => void;
    land: (id: string) => void;
}): LaterMessages {
    const { s } = p;
    let wanted = 0;

    /** The conversation's tab has this message: Next goes on there. */
    const handOver = (message: DocumentNode): boolean => {
        if (untrack(s.archiveZone) !== null || !p.conversation()?.takeOver(message)) return false;
        p.showConversation();
        return true;
    };

    /** The zone archived after the one shown; null: the current conversation follows. */
    const newerZone = async (): Promise<string | null> => {
        const rows = (await RpcApi.AgentSessionListArchivesCommand(TabRpcClient, { definition_id: s.props.agentId!, limit: 100 })) ?? [];
        const oldestFirst = [...rows].sort((a, b) => a.archived_at_ms - b.archived_at_ms);
        const at = oldestFirst.findIndex((a) => a.archive_zoneid === untrack(s.archiveZone));
        return oldestFirst[at + 1]?.archive_zoneid ?? null;
    };

    /** Loads what comes after the loaded lines. "there": it is shown already, here or in the conversation's tab. */
    const more = async (current: () => boolean): Promise<"loaded" | "replaced" | "there" | "end" | "failed"> => {
        // What should be shown could not be read: that comes first, not what is after it.
        if (untrack(s.loadError) && s.accLines.length === 0) {
            const placesItself = await s.act.again(() => !current());
            if (untrack(s.loadError)) return "failed";
            return placesItself ? "there" : "replaced";
        }
        const end = untrack(s.endLine);
        if (end < untrack(s.totalLines)) {
            await s.act.loadNewer();
            return untrack(s.endLine) > end ? "loaded" : "failed";
        }
        if (untrack(s.archiveZone) === null || !s.props.agentId) return "end";
        const zone = await newerZone();
        if (!current()) return "failed";
        if (zone === null && p.conversation()?.takeOverStart()) {
            p.showConversation();
            return "there";
        }
        batch(() => {
            s.setArchiveZone(zone);
            s.setMode(zone === null ? "jumped" : "archive");
        });
        await s.act.loadStatic(HISTORY_PAGE, { stay: true });
        return untrack(s.loadError) ? "failed" : "replaced";
    };

    const walk = async (from: DocumentNode | undefined): Promise<void> => {
        const mine = untrack(() => s.placeSeq);
        const current = (): boolean => !s.disposed && mine === s.placeSeq;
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
            const got = await more(current).catch(() => "failed" as const);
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
        take: (at, next) => {
            // A press while a page is on its way is one message more.
            if (wanted > 0) {
                wanted++;
                return true;
            }
            if (next) return handOver(next);
            // Following the current conversation to its end, on their own: the end is here.
            if (untrack(s.mode) === "live" && !p.conversation()) return false;
            wanted = 1;
            void walk(at).finally(() => (wanted = 0));
            return true;
        },
    };
}
