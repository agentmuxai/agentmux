// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One part's panel (docs/specs/SPEC_STATUS_BAR_SEPARATE_ITEMS_2026_12_17.md): the rows of that part only.
 * The ended panel is those rows and no button. The Vault panel is operator-only. The tasks panel lists its tasks
 * (TaskRows.tsx) once srv has sent them.
 */

import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { useTick } from "@/app/hook/useTick";
import { isParkedItem } from "@/app/notification/attention-go";
import { attentionTint } from "@/app/notification/attention-list";
import { createMemo, For, Match, Show, Switch, type Accessor, type JSX } from "solid-js";
import type { Summary, SummaryRow } from "./summary";
import type { PartId } from "./summary-kinds";
import { endedLine, goesAheadText, rowButton, rowButtonLabel, SUMMARY_TEXT } from "./summary-text";
import { TaskRows } from "./TaskRows";
import { waitedFor } from "./waited-for";

export type PanelPart = Exclude<PartId, "agents"> | "ended";

interface SummaryPopoverProps {
    anchor: PopoverAnchor;
    summary: Accessor<Summary>;
    part: PanelPart;
    onClose: () => void;
    /** What a row's button runs; the popover closes first. */
    go: (row: SummaryRow) => void;
}

const parkedRow = (row: SummaryRow): boolean => row.click.to === "pane" && isParkedItem(row.click.item);

function RowView(props: { row: SummaryRow; now: number; go: (row: SummaryRow) => void }): JSX.Element {
    const row = () => props.row;
    const anotherWindow = () => {
        const click = row().click;
        return click.to === "pane" && !click.item.local;
    };
    return (
        <li class="attention-list-row" data-part={row().part}>
            <div class="attention-list-text">
                <span class="attention-list-name" style={{ color: attentionTint(row().color) }}>
                    {row().name}
                </span>
                <span class="attention-list-what">
                    {row().what}
                    {anotherWindow() ? SUMMARY_TEXT.anotherWindow : ""}
                </span>
                <Show when={row().goesAheadAtMs}>
                    {(at) => <span class="attention-list-what">{goesAheadText(at(), props.now)}</span>}
                </Show>
            </div>
            <Show when={row().since > 0}>
                <span class="attention-list-age">{waitedFor(row().since, props.now)}</span>
            </Show>
            <Button density="compact" aria-label={rowButtonLabel(row().click, row().name, parkedRow(row()))} onClick={() => props.go(row())}>
                {rowButton(row().click, parkedRow(row()))}
            </Button>
        </li>
    );
}

function PartRows(props: { rows: SummaryRow[]; now: number; go: (row: SummaryRow) => void }): JSX.Element {
    return (
        <ul class="attention-list-rows">
            <For each={props.rows}>{(row) => <RowView row={row} now={props.now} go={props.go} />}</For>
        </ul>
    );
}

function EndedRows(props: { summary: Accessor<Summary>; now: number }): JSX.Element {
    return (
        <ul class="attention-list-rows">
            <For each={props.summary().ended}>
                {(ask) => (
                    <li class="attention-list-row" data-ended>
                        <div class="attention-list-text">
                            <span class="attention-list-name" style={{ color: attentionTint(ask.color) }}>
                                {ask.name}
                            </span>
                            <span class="attention-list-what">{ask.what}</span>
                            <span class="attention-list-what">{endedLine(ask)}</span>
                        </div>
                        <span class="attention-list-age">{waitedFor(ask.endedAt, props.now)}</span>
                    </li>
                )}
            </For>
        </ul>
    );
}

export const SummaryPopover = (props: SummaryPopoverProps): JSX.Element => {
    const tick = useTick(1_000);
    const now = createMemo(() => (tick(), Date.now()));
    const part = () => (props.part === "ended" ? undefined : props.summary().parts.find((item) => item.id === props.part));
    const title = () => (props.part === "ended" ? SUMMARY_TEXT.ended : SUMMARY_TEXT.section[props.part]);
    // The tasks panel's list is headed by what its rows are, not by the panel's own name again.
    const listTitle = () => (props.part === "tasks" ? SUMMARY_TEXT.needYou : title());
    const count = () => (props.part === "ended" ? props.summary().ended.length : (part()?.count ?? 0));
    const vault = () => props.part === "vault";
    const go = (row: SummaryRow) => {
        props.onClose();
        props.go(row);
    };
    return (
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-end"
            fitHeight
            onDismiss={props.onClose}
            class="attention-list"
            role="dialog"
            aria-label={title()}
            style={{ width: "360px" }}
        >
            <div class="attention-list-header">
                <span class="attention-list-title">{title()}</span>
                <span class="attention-list-count" data-operator-only={vault() ? "" : undefined} data-operator-item={vault() ? "" : undefined}>
                    {count()}
                </span>
            </div>
            <div class="attention-list-sections">
                <section class="attention-list-section" aria-label={listTitle()} data-operator-only={vault() ? "" : undefined} data-operator-item={vault() ? "" : undefined}>
                    <h3 class="attention-list-section-title">{listTitle()}</h3>
                    <Switch fallback={<PartRows rows={part()?.rows ?? []} now={now()} go={go} />}>
                        <Match when={props.part === "ended"}>
                            <EndedRows summary={props.summary} now={now()} />
                        </Match>
                        <Match when={props.part === "tasks"}>
                            <TaskRows now={now()} go={go} fallback={<PartRows rows={part()?.rows ?? []} now={now()} go={go} />} />
                        </Match>
                    </Switch>
                </section>
            </div>
        </AnchoredPopover>
    );
};

SummaryPopover.displayName = "SummaryPopover";
