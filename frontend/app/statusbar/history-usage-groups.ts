// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Which of the measured stores the history total counts. The total is the compacted conversation history only: the shared
 * pane-history store. The CLI's own session files, archived sessions, the jekt audit trail and each version's old copy are
 * still listed, in a group of their own, so nothing is hidden, but they are not in the number
 * (crates/srv-core/src/backend/history_usage.rs `compute`).
 */

import type { HistoryUsageStore } from "@/types/rpc/HistoryUsageStore";

/** The one store key the total counts. */
export const TOTAL_STORE_KEY = "pane-history";

export interface StoreGroups {
    /** The stores the total is made of. */
    counted: HistoryUsageStore[];
    /** The stores listed outside the total. */
    outside: HistoryUsageStore[];
}

export function groupStores(stores: readonly HistoryUsageStore[]): StoreGroups {
    return {
        counted: stores.filter((s) => s.key === TOTAL_STORE_KEY),
        outside: stores.filter((s) => s.key !== TOTAL_STORE_KEY),
    };
}
