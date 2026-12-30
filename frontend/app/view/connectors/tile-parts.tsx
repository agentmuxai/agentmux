// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a vendor's open tile is made of (docs/specs/SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27.md §2): one line per
// service, with its state and one button, then a line per account. Google's tile and AgentMux's are built from these.

import { Show, splitProps, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { Button, StatusDot, type StatusTone } from "@/app/element/ui";
import type { GoogleRow } from "./google-tile";
import "./tile-parts.scss";

export const tileChevron = (open: boolean) => (
    <i class={`fa-solid ${open ? "fa-chevron-down" : "fa-chevron-right"} tile-chevron`} aria-hidden="true" />
);

/** What can be open inside a tile: a row of Google's or of AgentMux's, or the AgentMux account line's Details. */
export type OpenRow = GoogleRow | "messages" | "github" | "assistants" | "account";

/** A row's one button. */
export interface TileRowAction {
    text: string;
    /** Its name for a screen reader, which says which row's it is. */
    name: string;
    accent?: boolean;
    disabled?: boolean;
    /** `row` is the row's own element. */
    onPress: (row: Element) => void;
}

interface TileRowProps {
    icon: JSX.Element;
    name: string;
    state: JSX.Element;
    /** The whole state, when the row may shorten it. */
    stateTip?: string | null;
    open: boolean;
    onToggle: () => void;
    action?: TileRowAction | null;
    /** What the open row holds. */
    children: JSX.Element;
    /** A mark of whose row it is (`data-google-row`). */
    [data: `data-${string}`]: string;
}

/** One service on a line, with its state and one button; the line opens for the rest. */
export function TileRow(props: TileRowProps): JSX.Element {
    const [own, data] = splitProps(props, ["icon", "name", "state", "stateTip", "open", "onToggle", "action", "children"]);
    return (
        <div class="tile-row" {...data}>
            <div class="tile-row-line">
                <Button variant="row" class="tile-row-head" aria-expanded={own.open} onClick={() => own.onToggle()}>
                    {tileChevron(own.open)}
                    <span class="tile-row-icon">{own.icon}</span>
                    <span class="tile-row-text">
                        <span class="tile-row-name">{own.name}</span>
                        <span class="tile-row-state" {...tip(own.stateTip ?? null)}>
                            {own.state}
                        </span>
                    </span>
                </Button>
                <Show when={own.action}>
                    {(action) => (
                        <Button
                            density="compact"
                            class="tile-row-action"
                            tone={action().accent ? "accent" : "neutral"}
                            aria-label={action().name}
                            disabled={action().disabled}
                            onClick={(e) => action().onPress(e.currentTarget.closest(".tile-row")!)}
                        >
                            {action().text}
                        </Button>
                    )}
                </Show>
            </div>
            <Show when={own.open}>
                <div class="tile-row-body">{own.children}</div>
            </Show>
        </div>
    );
}

/** An account line's "who": the vendor's mark, the account's name and its status dot. */
export function TileAccountWho(props: { mark: JSX.Element; who: string; tone: StatusTone; word: string }): JSX.Element {
    // By code points: an emoji at a display name's end stays whole.
    const letters = () => Array.from(props.who);
    return (
        <span class="tile-account-who">
            {props.mark}
            <span class="tile-account-name">
                {letters().slice(0, -3).join("")}
                <span class="tile-account-end">
                    {letters().slice(-3).join("")}
                    <StatusDot tone={props.tone} label={props.word} />
                </span>
            </span>
        </span>
    );
}
