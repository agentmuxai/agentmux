// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The one column the start screens share: logo, a title, one stack of rows or buttons, quiet links below
 * (SPEC_FRIENDLY_START_2026_12_31.md §4, §5).
 */

import { type JSX, Show } from "solid-js";

import logoUrl from "@/app/asset/logo-mark.svg?url";

import "./StartColumn.scss";

export function StartColumn(props: {
    title: string;
    /** Lines above the title (the foreman's greeting). */
    lead?: JSX.Element;
    children: JSX.Element;
    /** Quiet links below the body. */
    links?: JSX.Element;
    testId?: string;
}): JSX.Element {
    return (
        // What is pressed here is sent as the person, so no agent's UI query, click or keys may reach it.
        // `data-operator-item`: the person's own control, not a prompt that holds the panes' commands back.
        <div class="start-host" data-operator-only="Only the person can use the start screen." data-operator-item="">
            <div class="start-column" data-testid={props.testId}>
                <img class="start-logo" src={logoUrl} alt="" />
                {props.lead}
                <h1 class="start-title">{props.title}</h1>
                {props.children}
                <Show when={props.links}>
                    <div class="start-links">{props.links}</div>
                </Show>
            </div>
        </div>
    );
}
