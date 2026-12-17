// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One part's panel (docs/specs/SPEC_STATUS_BAR_SEPARATE_ITEMS_2026_12_17.md): the rows of that part only.
 * The ended panel is those rows and no button. The Vault panel is operator-only.
 */

import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { useTick } from "@/app/hook/useTick";
import { isParkedItem } from "@/app/notification/attention-go";
import { attentionTint } from "@/app/notification/attention-list";
import { createMemo, For, Show, type Accessor, type JSX } from "solid-js";
import type { Summary, SummaryRow } from "./summary";
import type { PartId } from "./summary-kinds";
import { endedLine, goesAheadText, rowButton, rowButtonLabel, SUMMARY_TEXT } from "./summary-text";
import { waitedFor } from "./waited-for";

export type PanelPart = Exclude<PartId, "agents"> | "ended";

export interface SummaryPopoverProps {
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
                <section class="attention-list-section" aria-label={title()} data-operator-only={vault() ? "" : undefined} data-operator-item={vault() ? "" : undefined}>
                    <h3 class="attention-list-section-title">{title()}</h3>
                    <Show when={props.part === "ended"} fallback={<ul class="attention-list-rows"><For each={part()?.rows ?? []}>{(row) => <RowView row={row} now={now()} go={go} />}</For></ul>}>
                        <EndedRows summary={props.summary} now={now()} />
                    </Show>
                </section>
            </div>
        </AnchoredPopover>
    );
};

SummaryPopover.displayName = "SummaryPopover";
