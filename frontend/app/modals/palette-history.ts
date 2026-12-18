// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The palette's history entries (SPEC_COMMAND_PALETTE_REACH_ANYTHING_2026_12_18 Phase 3): what
 * the person typed into agents, from srv's `agent.input-history-search`. This is the palette's
 * one remote source, handled so it can never delay or disturb local results: the query is
 * debounced, the call is capped, the answer is tagged with the query it belongs to (a late
 * answer for an older query is discarded), and the rows appear below the local ones only while
 * that query stands. Choosing one brings its agent forward, as an agent row does.
 */

import { createEffect, createMemo, createSignal } from "solid-js";
import { goToAgent } from "./palette-agents";
import type { CommandEntry } from "@/app/store/command-registry";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { InputHistoryItem } from "@/types/rpc/InputHistoryItem";

/** The palette group history entries belong to (they appear only while typing; browsing never lists them). */
export const HISTORY_GROUP = "History";

/** How long typing settles before srv is asked (the spec's constant, beside the keystroke budget). */
export const HISTORY_DEBOUNCE_MS = 250;

/** How many history rows a query may add below the local results, at most. */
export const HISTORY_LIMIT = 20;

/** One history entry's row: the words typed (one line), the agent's name as the detail. */
export function historyEntries(
    items: readonly InputHistoryItem[],
    nameOf: (agentId: string) => string | undefined,
    openAgent: typeof goToAgent = goToAgent,
): CommandEntry[] {
    return items.map((item) => {
        const name = nameOf(item.agent_id);
        return {
            id: `history:${item.agent_id}:${item.id}`,
            label: item.text.replace(/\s+/g, " ").trim(),
            category: HISTORY_GROUP,
            icon: "clock-rotate-left",
            detail: name,
            keywords: name ?? "",
            execute: async () => {
                await openAgent({ agent_id: item.agent_id, name: name ?? item.agent_id });
            },
        };
    });
}

interface Asked {
    query: string;
    items: InputHistoryItem[];
}

/**
 * The history rows for `query` while the palette is shown: nothing for an empty query, nothing
 * until typing has settled for `HISTORY_DEBOUNCE_MS`, and only the answer to the standing query —
 * an answer that lands after the words moved on is discarded, never shown under a newer query.
 */
export function usePaletteHistory(query: () => string, live: () => boolean): () => CommandEntry[] {
    const runtime = sharedAgentRuntime();
    const [asked, setAsked] = createSignal<Asked>({ query: "", items: [] });
    let timer: ReturnType<typeof setTimeout> | undefined;
    let ticket = 0;
    createEffect(() => {
        const shown = live();
        const q = query().trim();
        clearTimeout(timer);
        timer = undefined;
        // Hidden, or nothing typed: no call, and any answer still in flight is no longer today's.
        ticket++;
        if (!shown || q === "") return;
        timer = setTimeout(() => {
            timer = undefined;
            const mine = ++ticket;
            RpcApi.AgentInputHistorySearchCommand(TabRpcClient, { query: q, limit: HISTORY_LIMIT })
                .then((res) => {
                    if (mine === ticket) setAsked({ query: q, items: res.entries ?? [] });
                })
                .catch(() => {});
        }, HISTORY_DEBOUNCE_MS);
        return () => clearTimeout(timer);
    });
    return createMemo(() => {
        const standing = query().trim();
        const answer = asked();
        if (!live() || standing === "" || answer.query !== standing) return [];
        const rows = runtime.rows();
        return historyEntries(answer.items, (agentId) => rows.find((r) => r.agent_id === agentId)?.name);
    });
}
