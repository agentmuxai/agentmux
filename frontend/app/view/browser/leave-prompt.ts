// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A browser pane never asks "Leave site?": closing, navigating and reloading go ahead, and the host
 * answers the page's own prompt Leave (crates/cef/src/browser_pane/leaving.rs). What is left here is
 * the record of who closed a pane, so the host's log can say it was the person.
 */

// The blocks the person chose to close, until the window tells the host: the
// host's log says who closed a pane.
const personCloses = new Set<string>();

export function notePersonClose(blockIds: string[]): void {
    for (const blockId of blockIds) personCloses.add(blockId);
}

/** Whether the person chose to close `blockId`; asked once, as the pane closes. */
export function takePersonClose(blockId: string): boolean {
    return personCloses.delete(blockId);
}
