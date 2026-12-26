// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a click on an attention row or toast button does (SPEC_ATTENTION_TOAST_WITH_LINK_TO_AGENT_2026_11_02 §3.4):
 * an agent with a pane is revealed (`revealBlock`, the one reveal path); an agent that runs with no pane (parked)
 * has nothing to reveal, so it is opened (`openAgentInActiveTab`, the path every "Open" takes). A refusal is said
 * in a notice, since the row that was clicked has nowhere to say it.
 *
 * The block the click names can be stale (a registry row with no tab, a block from before the pane moved). A pane
 * that is shown, in this window or another, is the one to reveal. When nothing is shown, the agent is opened
 * instead of a notice that the pane is gone.
 */

import { isFailure, type SelectionResult } from "@/app/selection/selection-machine";
import { isParkedMeta } from "@/app/store/agent-parked";
import { openAgentInActiveTab } from "@/app/store/agent-runtime-live";
import { MOS, pushNotification } from "@/app/store/global";
import { revealBlock, selectionEpoch, tellRevealFailure } from "@/app/util/reveal-block";
import type { AgentRegistration } from "@/types/rpc/AgentRegistration";
import type { AttentionItem } from "./attention-list";
import { t } from "@/app/i18n/i18n";

type Goer = Pick<AttentionItem, "blockId" | "name" | "agentId">;
type RegRow = Pick<AgentRegistration, "agent_id" | "block_id" | "tab_id">;
type ShownPane = { agent_id: string; block_id: string; tab_id?: string };
type FocusTarget = { blockId: string; tabId?: string };

/** Whether the click opens the agent: it has an agent id and this window already knows its block is parked. The label of its button. */
export function isParkedItem(item: Pick<AttentionItem, "blockId" | "agentId">): boolean {
    return !!item.agentId && isParkedMeta(MOS.getObjectValue<Block>(MOS.makeORef("block", item.blockId))?.meta);
}

/** The block's meta, loaded when this window has not got it yet; absent when it cannot be loaded (the click then reveals). */
async function blockMeta(blockId: string): Promise<Record<string, unknown> | undefined> {
    const oref = MOS.makeORef("block", blockId);
    try {
        return (MOS.getObjectValue<Block>(oref) ?? (await MOS.reloadMuxObject<Block>(oref)))?.meta;
    } catch {
        return undefined;
    }
}

/** The agent id a pane's meta records, when the click itself did not name one. */
function agentIdFrom(meta: Record<string, unknown> | undefined): string | undefined {
    const id = meta?.["agentId"];
    return typeof id === "string" && id ? id : undefined;
}

/**
 * The block a click should show once its own block was not found. A registry row with no tab id cannot be looked
 * up by that tab. A pane that is shown, in this window or another, is still the one to reveal. Its tab comes from
 * that pane, not from the registry row.
 */
export function blockToFocus(
    clickBlockId: string,
    agentId: string | undefined,
    registry: readonly RegRow[],
    shown: readonly ShownPane[]
): FocusTarget {
    if (!agentId) return { blockId: clickBlockId };
    const panes = shown.filter((p) => p.agent_id === agentId && p.block_id);
    const pane = panes.find((p) => p.block_id === clickBlockId) ?? panes[0];
    if (pane) return { blockId: pane.block_id, ...(pane.tab_id ? { tabId: pane.tab_id } : {}) };
    const row = registry.find((r) => r.agent_id === agentId);
    if (row?.block_id && row.tab_id) return { blockId: row.block_id, tabId: row.tab_id };
    return { blockId: clickBlockId };
}

function revealMissed(result: SelectionResult | undefined): boolean {
    return !!result && isFailure(result) && result.reason === "not-found";
}

/** This window's open panes first, then every pane srv reports, for `agentId`. A registry read that fails is no row. */
async function whereAgentIs(agentId: string): Promise<{ registry: RegRow[]; shown: ShownPane[] }> {
    const [{ getOpenDefinitionMap }, { RpcApi }, { TabRpcClient }] = await Promise.all([
        import("@/app/store/agent-pane-state-store"),
        import("@/app/store/rpc-api"),
        import("@/app/store/rpc-util"),
    ]);
    const here = getOpenDefinitionMap().get(agentId);
    const [registry, remote] = await Promise.all([
        RpcApi.GetReactiveRegistrationsCommand(TabRpcClient, { agent_id: agentId })
            .then((r) => (r?.local ? [r.local] : []))
            .catch(() => [] as RegRow[]),
        RpcApi.AgentOpenPanesCommand(TabRpcClient, {})
            .then((r) =>
                (r?.panes ?? []).map((p) => ({
                    agent_id: p.agent_id,
                    block_id: p.block_id,
                    ...(p.tab_id ? { tab_id: p.tab_id } : {}),
                }))
            )
            .catch(() => [] as ShownPane[]),
    ]);
    const shown = here ? [{ agent_id: agentId, block_id: here }, ...remote] : remote;
    return { registry, shown: shown.filter((p) => p.agent_id === agentId && p.block_id) };
}

/** Open the agent, and say why when that is refused. */
async function openOrNotice(agentId: string, name: string): Promise<void> {
    const why = await openAgentInActiveTab({ agent_id: agentId, name });
    if (!why) return;
    pushNotification({
        icon: "triangle-exclamation",
        type: "error",
        title: t("openFailed.named", { name }),
        message: why,
        timestamp: new Date().toISOString(),
        expiration: Date.now() + 8000,
    });
}

/** Say a reveal failure, except a miss (the caller opens the agent) and a newer click taking over. */
function sayUnlessMiss(blockId: string, result: SelectionResult | undefined): void {
    if (result && isFailure(result) && result.reason !== "not-found" && result.reason !== "superseded") {
        tellRevealFailure(blockId, result, "attention");
    }
}

/** The click's block was not found. Reveal the pane that is shown, or open the agent when none is. */
async function showShownOrOpen(agentId: string, name: string, clickBlockId: string, generation: number): Promise<void> {
    const moved = selectionEpoch();
    const place = await whereAgentIs(agentId);
    // A newer attention click, or the person selecting something else, wins over this delayed fallback.
    if (generation !== attentionGeneration || selectionEpoch() !== moved) return;
    const target = blockToFocus(clickBlockId, agentId, place.registry, place.shown);
    if (target.blockId !== clickBlockId) {
        const again = await revealBlock(target.blockId, {
            source: "attention",
            quiet: true,
            ...(target.tabId ? { tabId: target.tabId } : {}),
        });
        if (!revealMissed(again)) {
            sayUnlessMiss(target.blockId, again);
            return;
        }
    }
    await openOrNotice(agentId, name);
}

/** The newest attention click; a delayed earlier click sees it changed and stops before acting. */
let attentionGeneration = 0;

/** A click that has to look something up before it can show anything starts here. The answer says whether it may still act: no
 *  newer attention click was made since, and the person selected nothing else. */
export function attentionClick(): () => boolean {
    const generation = ++attentionGeneration;
    const moved = selectionEpoch();
    return () => generation === attentionGeneration && selectionEpoch() === moved;
}

/** Take the person to `item`; resolves once the pane is shown or the agent is opened. */
export async function goToAttention(item: Goer): Promise<void> {
    const generation = ++attentionGeneration;
    if (!item.blockId) {
        if (item.agentId) await openOrNotice(item.agentId, item.name);
        return;
    }
    const moved = selectionEpoch();
    const meta = await blockMeta(item.blockId);
    if (generation !== attentionGeneration || selectionEpoch() !== moved) return;
    const agentId = item.agentId || agentIdFrom(meta);
    if (agentId && isParkedMeta(meta)) {
        await openOrNotice(agentId, item.name);
        return;
    }
    // Quiet when we can still open the agent: a miss is not yet a notice.
    const result = await revealBlock(item.blockId, { source: "attention", ...(agentId ? { quiet: true } : {}) });
    if (revealMissed(result) && agentId) {
        await showShownOrOpen(agentId, item.name, item.blockId, generation);
        return;
    }
    if (agentId) sayUnlessMiss(item.blockId, result);
}
