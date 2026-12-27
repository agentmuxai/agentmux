// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The head of every Fleet row (local, another computer's, stopped): the leading controls in fixed cells, then one
 * line that wraps like text, with the status pinned at its top right. Every mark a row carries is a child of that
 * line, so a new one lands in it by itself (swarm-row-tags.render.test.tsx fails for one drawn elsewhere).
 * docs/specs/SPEC_FLEET_ROW_ONE_WRAPPING_LINE_2026_12_27.md
 */

import { onMount, Show, type JSX } from "solid-js";
import { installCutTips } from "./swarm-row-cut-tips";

export function RowHead(props: {
    /** Prefix of the status's and the line's element ids, for the card that labels itself with them. */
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
    /** Icon, name, then every tag, in that order. */
    children: JSX.Element;
}): JSX.Element {
    let line!: HTMLDivElement;
    onMount(() => installCutTips(line.ownerDocument.defaultView));
    return (
        <div class={`swarm-agent-row${props.class ? ` ${props.class}` : ""}`}>
            <span class="swarm-row-lead">
                <span class="swarm-row-lead__select">{props.select}</span>
                <span class="swarm-row-lead__supervisor">{props.supervisor}</span>
                <span class="swarm-row-lead__chevron">{props.chevron}</span>
            </span>
            <div class="swarm-row-line" ref={line} id={props.id && `${props.id}-line`}>
                <Show when={props.status}>
                    <span class="swarm-row-status" id={props.id && `${props.id}-status`}>
                        {props.status}
                    </span>
                </Show>
                {props.children}
            </div>
            <Show when={props.actions}>
                <span class="swarm-row-actions">{props.actions}</span>
            </Show>
        </div>
    );
}
