// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The words for a reveal that did not show its pane, and the one failure among them that is not a
// timing miss: the pane's workspace is open in no window and a window could not be opened on it.
// Pure, so a caller that reports the failure itself (a parked agent's Open) and the tests can read
// them without loading the reveal's layout and selection machinery.

import { isFailure, type SelectionFailure, type SelectionResult } from "./selection-machine";

/** `remote-failed`'s detail when the pane's workspace is open in no window and a window could not be opened on it. */
export const WORKSPACE_CLOSED = "workspace-closed";

/** `remote-failed`'s detail when the other window closed before it answered (srv's `WINDOW_CLOSED`). */
const WINDOW_CLOSED = "window-closed";

/** `remote-failed`'s detail when the other window showed the pane but could not be brought to the front. */
export const WINDOW_NOT_RAISED = "window-not-raised";

/** What the notice says for each reason a pane could not be shown. */
const FAIL_TEXT: Record<string, string> = {
    "not-found": "it is no longer open",
    unplaced: "it has no pane in its tab",
    mismatch: "it did not come to the front",
    stuck: "it did not respond in time",
    "remote-timeout": "the other window did not answer",
    "remote-failed": "the other window could not show it",
    gone: "it was just closed",
    error: "something went wrong",
};

export function failText(reason: string, detail?: string): string {
    if (reason === "remote-failed" && detail === WORKSPACE_CLOSED) {
        return "it is in a workspace no window has open, and a window could not be opened on it";
    }
    if (reason === "remote-failed" && detail === WINDOW_CLOSED) return "the other window was closed";
    if (reason === "remote-failed" && detail === WINDOW_NOT_RAISED) return "its window could not be brought to the front";
    return FAIL_TEXT[reason] ?? reason;
}

/** The reveal's own words for why it did not show the pane. */
export function revealFailureText(result: SelectionFailure): string {
    return failText(result.reason, result.detail);
}

/** Whether a reveal failed for that one reason: the pane's workspace is open in no window and a window could
 *  not be opened on it. Every other failure (a slow layout, a newer request taking over) leaves the pane in a
 *  tab, and is not the same answer. */
export function isWorkspaceClosedFailure(result: SelectionResult): boolean {
    return isFailure(result) && result.reason === "remote-failed" && result.detail === WORKSPACE_CLOSED;
}

/** The notice for a request that is still going on past the time it should take, naming what it waits for. */
export function stillWaitingText(name: string, on: string): string {
    return `Still opening ${name}: waiting for ${on}.`;
}

/** Whether a reveal ended because the tab lists the pane and its layout is loaded, yet it has no pane to show. For a
 *  pane whose open had already worked (its block is back in its tab), that is not a failure of the open: the window
 *  still holds the old parked state, and the pane shows when it catches up. */
export function isUnplacedShow(result: SelectionResult): boolean {
    return isFailure(result) && result.reason === "unplaced";
}

/** The neutral notice for a pane that is open and has no pane in its tab yet. */
export function slowShowText(name: string): string {
    return `${name} is open, but its tab has no pane for it yet. Click it again to bring it to the front.`;
}
