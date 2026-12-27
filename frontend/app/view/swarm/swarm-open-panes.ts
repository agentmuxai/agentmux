// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { MOS } from "@/app/store/global";
import { hasRenderableBlock, holdsNoAgent } from "./swarm-row-filter";
import { isParkedMeta } from "./swarm-open-parked";

/**
 * Block IDs of agents whose panes are open in this window/workspace but lack a live controller
 * (e.g. an agent whose launch stopped at sign-in after an app restart). Parked blocks and blocks
 * holding no agent are omitted.
 */
export function openAgentBlockIds(): string[] {
    try {
        return sharedAgentRuntime()
            .rows()
            .flatMap((r) => {
                if (!r.block_id) return [];
                const block = MOS.getMuxObjectAtom<Block>(`block:${r.block_id}`)();
                const isLoading = MOS.getMuxObjectLoadingAtom(`block:${r.block_id}`)() !== false;
                if (!hasRenderableBlock(block, isLoading) || isParkedMeta(block?.meta) || holdsNoAgent(block?.meta)) return [];
                return [r.block_id];
            });
    } catch {
        return [];
    }
}
