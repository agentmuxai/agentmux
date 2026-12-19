// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agents item's panel: every runtime, waiting ones first, with the state the Swarm's runtime chip uses,
 * the pane's status line when it has one, the Kanban task the Swarm card's chip shows, and Go.
 */

import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { attentionTint } from "@/app/notification/attention-list";
import { isParkedItem } from "@/app/notification/attention-go";
import { MOS } from "@/app/store/global";
import { readPaneSummary } from "@/app/store/swarm-line";
import { AgentRuntimeChip } from "@/app/view/agent/components/AgentRuntimeChip";
import { HeldTaskChip } from "@/app/view/kanban/kanban-held";
import { For, Show, type JSX } from "solid-js";
import type { AgentRosterRow, SummaryClick } from "./summary";
import { rowButton, rowButtonLabel, SUMMARY_TEXT } from "./summary-text";
import { t } from "@/app/i18n/i18n";

/** The status line the pane would show. Absent when the agent has no block, or the block has no line. */
function paneLine(blockId: string | undefined): string | null {
    if (!blockId) return null;
    const meta = MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", blockId))()?.meta;
    return meta ? readPaneSummary(meta as Record<string, unknown>) : null;
}

function clickOf(row: AgentRosterRow): SummaryClick {
    // With a pane it is revealed; with none (never given one, or parked) the click opens the agent itself.
    return { to: "pane", item: { blockId: row.blockId ?? "", name: row.name, agentId: row.agentId, color: row.color, what: "", since: 0, local: true } };
}

function AgentRosterLine(props: { row: AgentRosterRow; go: (row: AgentRosterRow) => void }): JSX.Element {
    const row = () => props.row;
    const line = () => paneLine(row().blockId);
    const click = () => clickOf(row());
    const opensAgent = () => !row().blockId || isParkedItem({ blockId: row().blockId!, agentId: row().agentId });
    return (
        <li class="attention-list-row" data-agent={row().agentId} data-waiting={row().waiting ? "" : undefined}>
            <div class="attention-list-text">
                <span class="attention-list-name" style={{ color: attentionTint(row().color) }}>
                    {row().name}
                </span>
                <AgentRuntimeChip state={row().state} detail={row().detail} blocked={row().blocked} />
                <Show when={line()}>{(text) => <span class="attention-list-what">{text()}</span>}</Show>
                <Show when={row().blockId}>{(blockId) => <HeldTaskChip blockId={blockId()} />}</Show>
            </div>
            <Button density="compact" aria-label={rowButtonLabel(click(), row().name, opensAgent())} onClick={() => props.go(row())}>
                {rowButton(click(), opensAgent())}
            </Button>
        </li>
    );
}

export function AgentsPanel(props: {
    anchor: PopoverAnchor;
    rows: AgentRosterRow[];
    onClose: () => void;
    onOpenSwarm: () => void;
    go: (click: SummaryClick) => void;
}): JSX.Element {
    const go = (row: AgentRosterRow) => {
        props.onClose();
        props.go(clickOf(row));
    };
    return (
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-end"
            fitHeight
            onDismiss={props.onClose}
            class="attention-list"
            role="dialog"
            aria-label={SUMMARY_TEXT.section.agents}
            style={{ width: "360px" }}
        >
            <div class="attention-list-header">
                <span class="attention-list-title">{SUMMARY_TEXT.section.agents}</span>
                <span class="attention-list-count">{props.rows.length}</span>
            </div>
            <div class="attention-list-sections">
                <Show when={props.rows.length > 0} fallback={<div class="attention-list-empty">{t("summaryText.noAgents")}</div>}>
                    <ul class="attention-list-rows">
                        <For each={props.rows}>{(row) => <AgentRosterLine row={row} go={go} />}</For>
                    </ul>
                </Show>
            </div>
            <div class="attention-list-footer">
                <Button
                    density="compact"
                    onClick={() => {
                        props.onClose();
                        props.onOpenSwarm();
                    }}
                >
                    {SUMMARY_TEXT.swarm}
                </Button>
            </div>
        </AnchoredPopover>
    );
}
