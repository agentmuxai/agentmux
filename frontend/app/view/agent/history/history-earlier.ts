// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What lies before the History reader's loaded messages, for the Up jump: an older page, then the
 * conversation archived before the one shown, newest first.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { batch, createEffect, createSignal, untrack } from "solid-js";
import type { EarlierMessages } from "../hooks/usePersonMessageJump";
import type { HistoryReader } from "./history-reader-state";

type Archive = { archive_zoneid: string; archived_at_ms: number };

/** The archive before the one shown (null: the current conversation), in a newest-first list. */
function olderThan(newestFirst: Archive[], shown: string | null): Archive | undefined {
    if (shown === null) return newestFirst[0];
    const at = newestFirst.findIndex((a) => a.archive_zoneid === shown);
    return at < 0 ? undefined : newestFirst[at + 1];
}

export function historyEarlierMessages(s: HistoryReader): EarlierMessages {
    // Null until read, and again if a read fails: unknown, so Up stays offered.
    const [archives, setArchives] = createSignal<Archive[] | null>(null);
    const list = async (agentId: string): Promise<Archive[]> => {
        const rows = await RpcApi.AgentSessionListArchivesCommand(TabRpcClient, { definition_id: agentId, limit: 100 });
        const newestFirst = [...(rows ?? [])].sort((a, b) => b.archived_at_ms - a.archived_at_ms);
        setArchives(newestFirst);
        return newestFirst;
    };
    // Asked again after each load: "New conversation" adds an archive while a reader is open.
    createEffect(() => {
        const agentId = s.props.agentId;
        if (!s.loading() && agentId) void list(agentId).catch(() => setArchives(null));
    });

    return {
        may: () => {
            if (s.historyOffset() > 0) return true;
            if (!s.props.agentId) return false;
            const known = archives();
            return known === null || olderThan(known, s.archiveZone()) !== undefined;
        },
        reach: async () => {
            // Nothing is known about what is earlier until the page being read has arrived.
            if (untrack(s.loading) || untrack(s.loadingOlder)) return "failed";
            const offset = untrack(s.historyOffset);
            if (offset > 0) {
                await s.act.loadOlder();
                return untrack(s.historyOffset) < offset ? "loaded" : "failed";
            }
            const agentId = s.props.agentId;
            if (!agentId) return "none";
            try {
                const next = olderThan(await list(agentId), untrack(s.archiveZone));
                if (!next || s.disposed) return "none";
                batch(() => {
                    s.setArchiveZone(next.archive_zoneid);
                    s.setMode("archive");
                });
                await s.act.loadStatic(undefined, { stay: true });
                return untrack(s.loadError) ? "failed" : "replaced";
            } catch {
                return "failed";
            }
        },
    };
}
