// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createMemo, createRoot, type Accessor } from "solid-js";
import { sameList } from "@/app/util/select-trace";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { MOS } from "@/app/store/global";
import { hasRenderableBlock, holdsNoAgent } from "./swarm-row-filter";
import { isParkedMeta } from "./swarm-open-parked";

/**
 * Derives the block IDs of open signed-out agent panes that lack controllers
 * (e.g. an agent whose launch stopped at sign-in after an app restart).
 * Parked blocks and blocks holding no agent are omitted.
 */
function computeOpenSignedOutBlockIds(): string[] {
    return sharedAgentRuntime()
        .rows()
        .flatMap((r) => {
            if (r.state !== "signed_out" || !r.block_id) return [];
            const block = MOS.getMuxObjectAtom<Block>(`block:${r.block_id}`)();
            const isLoading = MOS.getMuxObjectLoadingAtom(`block:${r.block_id}`)() !== false;
            if (!hasRenderableBlock(block, isLoading) || isParkedMeta(block?.meta) || holdsNoAgent(block?.meta)) return [];
            return [r.block_id];
        });
}

let memo: Accessor<string[]> | undefined;

/**
 * Block IDs of agents whose panes are open in this window/workspace, in state signed_out,
 * but lack a live controller (e.g. an agent whose launch stopped at sign-in after an app restart).
 * Parked blocks and blocks holding no agent are omitted.
 *
 * Placed behind a memo using sameList so that unrelated runtime row changes (which fire on every
 * agent's event) do not rebuild the tree when the list of signed-out block IDs is unchanged.
 */
export function openAgentBlockIds(): string[] {
    if (!memo) {
        memo = createRoot(() =>
            createMemo<string[]>(() => computeOpenSignedOutBlockIds(), [], { equals: sameList })
        );
    }
    return memo();
}

/** Reset the memo instance between unit test runs. */
export function _resetOpenAgentBlockIdsMemoForTest(): void {
    memo = undefined;
}
