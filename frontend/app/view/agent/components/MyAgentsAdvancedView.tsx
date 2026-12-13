// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Advanced view of a My Agents row's panel: what is rarely needed for one agent. Today that is its instruction sets
 * (the stored "bundles"), with how many it has picked, so an agent that already has some shows them here and nothing is
 * hidden (docs/specs/SPEC_BUNDLES_BECOME_INSTRUCTION_SETS_IN_ADVANCED_2026_12_12.md §3).
 */

// reactive-coverage: one-shot the count is read when the view opens; the list is edited in a view of its own, and coming back to this one asks again

import { createResource, Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { RecentSessionRow } from "@/types/rpc/RecentSessionRow";
import type { RowPanels } from "./my-agents-list-panels";

interface AdvancedViewProps {
    row: RecentSessionRow;
    panels: Pick<RowPanels, "openSubView">;
}

/** How many instruction sets the agent has picked; 0 when they can't be read (the editor shows why). */
async function pickedCount(agentId: string): Promise<number> {
    try {
        return (await RpcApi.GetAgentBundlesCommand(TabRpcClient, { agent_id: agentId })).bundle_ids.length;
    } catch {
        return 0;
    }
}

export const MyAgentsAdvancedView = (props: AdvancedViewProps): JSX.Element => {
    const [picked] = createResource(() => props.row.definition_id, pickedCount);
    return (
        <div class="agent-row-panel-actions-view agent-row-panel-advanced" data-testid="agent-row-advanced">
            <div class="agent-row-panel-actions">
                <Button
                    icon="layer-group"
                    data-testid="agent-my-agents-bundles"
                    onClick={() => props.panels.openSubView(props.row, "bundles")}
                >
                    {t("myAgentsRow.bundles")}
                </Button>
                <Show when={(picked() ?? 0) > 0}>
                    <span class="agent-row-panel-count" data-testid="agent-my-agents-bundles-count">
                        {t("myAgentsRow.bundlesPicked", { count: picked() ?? 0 })}
                    </span>
                </Show>
            </div>
        </div>
    );
};

MyAgentsAdvancedView.displayName = "MyAgentsAdvancedView";
