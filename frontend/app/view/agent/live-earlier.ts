// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What lies before an agent pane's loaded messages, for the Up jump (hooks/usePersonMessageJump.ts).
 * Where the pane itself pages back, an older page is loaded and walked. Where the live view ends (turns
 * rolled off, or the start of the conversation with older ones archived), Agent History opens as a tab
 * of the same pane, just before that point.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { Accessor } from "solid-js";
import { earlierPosition, hasGap } from "../../agent-model/jump-to-message";
import type { DocumentNode } from "../../agent-model/types";
import { makeHistoryAt } from "./history/history-start-at";
import type { EarlierMessages } from "./hooks/walk-back";
import { openOrFocusHistoryTab } from "./open-history-tab";

/** Older pages loaded into the live pane by one press before History takes over, which pages in far larger steps. */
export const LIVE_OLDER_TRIES = 5;

export function liveEarlierMessages(p: {
    blockId: string;
    /** The agent's definition id; absent where there is no History tab to open. */
    agentId: string | undefined;
    history: {
        historyOffset: Accessor<number>;
        loadOlder: () => Promise<void>;
        loadingOlder: Accessor<boolean>;
        /** The first read has not ended: an offset of 0 says nothing yet. */
        opening: Accessor<boolean>;
        /** The first read failed: an offset of 0 is not the start of the conversation. */
        openFailed: Accessor<boolean>;
    };
    /** Older turns have left the live view, so paging it back would skip them. */
    rolledOff: Accessor<boolean>;
    /** The pane has room for older pages. */
    canPageOlder: Accessor<boolean>;
    nodes: Accessor<readonly DocumentNode[]>;
}): EarlierMessages {
    const open = (at: Parameters<typeof makeHistoryAt>[0], left: () => boolean, further: () => number) =>
        openOrFocusHistoryTab({ currentBlockId: p.blockId, agentId: p.agentId!, at: makeHistoryAt({ ...at, prompt: "before" }), left, further });
    const isCut = (): boolean => p.rolledOff() || hasGap(p.nodes());
    return {
        may: () => !!p.agentId || p.history.historyOffset() > 0,
        whole: () => !isCut() && p.history.historyOffset() === 0 && !p.history.opening() && !p.history.openFailed(),
        reading: () => p.history.opening() || p.history.loadingOlder(),
        ahead: () => {
            if (p.history.historyOffset() > 0 && p.canPageOlder() && !isCut()) void p.history.loadOlder();
        },
        reach: async (tries, stopped, further) => {
            const cut = isCut();
            const offset = p.history.historyOffset();
            if (offset > 0 && (!p.agentId || (!cut && tries < LIVE_OLDER_TRIES))) {
                await p.history.loadOlder();
                return p.history.historyOffset() < offset ? "loaded" : "failed";
            }
            const unread = p.history.openFailed();
            if (!p.agentId) return unread ? "failed" : "none";
            if (cut || offset > 0 || unread) {
                await open(earlierPosition(p.nodes()) ?? {}, stopped, further);
                return "left";
            }
            // The whole conversation is here: only an archived one can hold something earlier.
            try {
                const archives = await RpcApi.AgentSessionListArchivesCommand(TabRpcClient, { definition_id: p.agentId, limit: 100 });
                if (stopped()) return "left";
                const newest = [...(archives ?? [])].sort((a, b) => b.archived_at_ms - a.archived_at_ms)[0];
                if (!newest) return "none";
                await open({ zone: newest.archive_zoneid }, stopped, further);
                return "left";
            } catch {
                return "failed";
            }
        },
    };
}
