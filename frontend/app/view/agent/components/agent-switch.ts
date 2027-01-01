// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "Switch to existing" from My Agents: bring the agent's existing pane into view and focus it, whether it is in
 * another tab, another window, a tab whose layout is still loading, or parked with no pane shown (then it is reopened
 * where it was, in a window with its pane focused, as store/agent-parked.ts does). A pane that can no longer be found
 * answers with the reason for the panel to show beside "Open here".
 */

import { t } from "@/app/i18n/i18n";
import { isParkedMeta } from "@/app/store/agent-parked";
import { openAgentInActiveTab } from "@/app/store/agent-runtime-live";
import { revealFailureText } from "@/app/selection/reveal-failure";
import { isFailure } from "@/app/selection/selection-machine";
import { loadObject, revealBlock } from "@/app/util/reveal-block";
import type { SwitchToExistingResult } from "./MyAgentsList";

function metaText(meta: Block["meta"] | undefined, key: string): string | undefined {
    const value = meta?.[key];
    return typeof value === "string" && value !== "" ? value : undefined;
}

export async function switchToExistingAgent(blockId: string): Promise<SwitchToExistingResult> {
    const block = await loadObject<Block>("block", blockId);
    const meta = block?.meta;
    if (isParkedMeta(meta)) {
        const agentId = metaText(meta, "agentInstanceId") ?? metaText(meta, "agentId");
        if (agentId) {
            const name = metaText(meta, "agentName") ?? metaText(meta, "title") ?? metaText(meta, "name") ?? agentId;
            const why = await openAgentInActiveTab({ agent_id: agentId, name });
            if (!why) return { ok: true };
            return { ok: false, message: t("myAgentsRow.switchFailed", { reason: why }) };
        }
    }
    const result = await revealBlock(blockId, { source: "picker", quiet: true, requireRaised: true });
    if (!isFailure(result) || result.reason === "superseded") return { ok: true };
    return { ok: false, message: t("myAgentsRow.switchFailed", { reason: revealFailureText(result) }) };
}
