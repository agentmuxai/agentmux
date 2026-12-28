// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The head of every Fleet row (local, another computer's, stopped): the leading controls in fixed cells, then one
 * line that wraps like text, with the status pinned at its top right. Every mark a row carries is a child of that
 * line's group of marks, so a new one lands in it by itself (swarm-row-tags.render.test.tsx fails for one drawn
 * elsewhere). The group has no box of its own; it is there so a card can describe itself by the marks alone, without
 * reading out again the name and the state that name it.
 * docs/specs/SPEC_FLEET_ROW_ONE_WRAPPING_LINE_2026_12_27.md
 */

import { children, onMount, Show, type JSX } from "solid-js";
import { installCutTips } from "./swarm-row-cut-tips";

export function RowHead(props: {
    /** Prefix of the status's and the marks' element ids, for the card that labels and describes itself with them. */
    id?: string;
    /** The fleet-selection checkbox; a spacer of its width when the row has none. */
    select?: JSX.Element;
    /** The Supervisor button, right of the checkbox; a spacer when the agent has none. */
    supervisor?: JSX.Element;
    /** The collapse chevron of a row with children. */
    chevron?: JSX.Element;
    /** Pinned at the top right: the line wraps around it. */
    status?: JSX.Element;
    /** A stopped agent's buttons: at the row's right, on a line of their own in a thin pane. */
    actions?: JSX.Element;
    class?: string;
    /** The icon, then the name. */
    identity?: JSX.Element;
    /** Every tag, count and note, in order. */
    children: JSX.Element;
}): JSX.Element {
    let line!: HTMLDivElement;
    // Each read of a JSX prop builds it again, so what is both tested for and drawn is resolved once. A status that
    // turns out to be nothing (another computer's row with no state to report) then keeps no box.
    const status = children(() => props.status);
    const actions = children(() => props.actions);
    onMount(() => installCutTips(line.ownerDocument.defaultView));
    return (
        <div class={`swarm-agent-row${props.class ? ` ${props.class}` : ""}`}>
            <span class="swarm-row-lead">
                <span class="swarm-row-lead__select">{props.select}</span>
                <span class="swarm-row-lead__supervisor">{props.supervisor}</span>
                <span class="swarm-row-lead__chevron">{props.chevron}</span>
            </span>
            <div class="swarm-row-line" ref={line}>
                <Show when={status()}>
                    <span class="swarm-row-status" id={props.id && `${props.id}-status`}>
                        {status()}
                    </span>
                </Show>
                {/* The icon and the name travel together in a narrow pane: neither is left on a line without the other. */}
                <span class="swarm-row-identity">{props.identity}</span>
                <span class="swarm-row-marks" id={props.id && `${props.id}-marks`}>
                    {props.children}
                </span>
            </div>
            <Show when={actions()}>
                <span class="swarm-row-actions">{actions()}</span>
            </Show>
        </div>
    );
}
