// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The host has one sign-in slot for the whole app. So every sign-in is asked for under an id of its own, and every
// cancel names one: a pane that closes, or a clean-up that comes late, can end only its own.

/** The id of the sign-in each pane asked for last, which its Cancel and its closing name. */
const paneLogins = new Map<string, string>();

/** A new sign-in's id, unique across this app's windows. `pane`: the pane that asks, which then answers for it. */
export function newLoginId(pane?: string): string {
    const id = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;
    if (pane) paneLogins.set(pane, id);
    return id;
}

/** The sign-in `pane` asked for last, or undefined if it never asked for one. */
export function paneLoginId(pane: string): string | undefined {
    return paneLogins.get(pane);
}
