// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How each ghost-text next-prompt suggestion ended, so srv can count it beside the call outcomes
 * (`ambient.outcomes`: "N taken with Tab, M dismissed"). Counts only: no text leaves the pane.
 *
 * One suggestion at a time is on screen per pane. It ends when the person's next request starts a turn
 * (`useNextPromptSuggestion`'s guard 1): `tab` if they took it with Tab or Right Arrow first, `dismissed`
 * if they sent something else. The ending is sent with the pane's next suggestion request (`previous`), so
 * it needs no call of its own; one that never gets a next request (the pane closed) is not counted.
 */

type SuggestionEnding = "tab" | "dismissed";

/** The suggestion on screen, by pane, and whether it has been taken. */
const onScreen = new Map<string, { taken: boolean }>();
/** An ending not yet reported, by pane. */
const unreported = new Map<string, SuggestionEnding>();

/** A suggestion was written for the pane's composer. A suggestion it replaces is dropped uncounted. */
export function noteSuggestionShown(blockId: string): void {
    onScreen.set(blockId, { taken: false });
}

/** The person took the suggestion on screen into the composer (Tab or Right Arrow). */
export function noteSuggestionTaken(blockId: string): void {
    const shown = onScreen.get(blockId);
    if (shown) shown.taken = true;
}

/**
 * The pane took the suggestion off the screen itself. An untaken one was not
 * dismissed: the person never chose to send something else.
 */
export function noteSuggestionCleared(blockId: string): void {
    const shown = onScreen.get(blockId);
    if (!shown || shown.taken) return;
    onScreen.delete(blockId);
}

/** A new request of the person's started a turn: the suggestion on screen, if any, has ended. */
export function noteSuggestionEnded(blockId: string): void {
    const shown = onScreen.get(blockId);
    if (!shown) return;
    onScreen.delete(blockId);
    unreported.set(blockId, shown.taken ? "tab" : "dismissed");
}

/** The ending to report with the pane's next request, once. */
export function takeUnreportedEnding(blockId: string): SuggestionEnding | undefined {
    const ending = unreported.get(blockId);
    unreported.delete(blockId);
    return ending;
}

/** Drops everything held for a pane (a pane that is gone, or a test's own). */
export function forgetSuggestionFeedback(blockId: string): void {
    onScreen.delete(blockId);
    unreported.delete(blockId);
}
