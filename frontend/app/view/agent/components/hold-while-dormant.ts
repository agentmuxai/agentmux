// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createComputed, createSignal, untrack, type Accessor } from "solid-js";

/**
 * `value`, but frozen at what it was while `dormant` is true, and caught up the moment it is not.
 *
 * For what a pane writes to the page that nobody can see: a tool row's open/closed and status classes and its panel's `inert`
 * flip on every tool call of an agent that streams on a hidden tab, and each flip makes the page work out the style of the
 * whole row under it. With many agents streaming that is most of the page's style work, for panes on screen nowhere. A
 * dormant pane keeps showing what it showed (its body is held the same way: `bodyShowing`), and the row takes its current
 * state in one write when the pane is shown again.
 */
export function heldWhileDormant<T>(value: Accessor<T>, dormant: Accessor<boolean>): Accessor<T> {
    const [shown, setShown] = createSignal<T>(untrack(value));
    createComputed(() => {
        const next = value();
        if (!dormant()) setShown(() => next);
    });
    return shown;
}
