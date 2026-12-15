// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The hand-off card's Done check (docs/specs/SPEC_PROMPT_CARDS_COLOURED_BY_TYPE_2026_12_15.md §4). A hand-off asks the person
 * to do something in the page that an agent cannot; hand-offs were being answered Done within seconds with nothing done.
 * So Done is checked against evidence that something happened since the card appeared: the page's address or title changed.
 * With none, Done opens an inline "Did you finish?" panel (never a modal, never a silent refusal: a hand-off can finish
 * with no visible change), and the answer is logged with how it was given.
 */

/** What the page looked like when the card appeared. */
export type HandoffBaseline = { url: string; title: string; at: number };

export function handoffBaseline(page: { url: string; title: string }, now: number): HandoffBaseline {
    return { url: page.url, title: page.title, at: now };
}

/**
 * Whether the page's address or title is other than when the card appeared. A title counts only when it was the page's own
 * at both moments: the pane shows a stand-in until the real title loads, and that arriving is not the person doing anything.
 * The caller passes "" for a stand-in.
 */
export function handoffPageChanged(base: HandoffBaseline, page: { url: string; title: string }): boolean {
    if (page.url !== base.url) return true;
    return base.title !== "" && page.title !== "" && page.title !== base.title;
}

/** How the person gave the answer: after how many seconds, and whether the page had changed or they confirmed it hadn't. */
export type HandoffAnswer = { seconds: number; changed: boolean };

export function handoffAnswer(base: HandoffBaseline, changed: boolean, now: number): HandoffAnswer {
    return { seconds: Math.max(0, Math.round((now - base.at) / 1000)), changed };
}

/** The one log line for a hand-off's Done, so a real hand-off can be told from a reflex click. */
export function handoffAnswerLine(id: string, answer: HandoffAnswer): string {
    return `[browser-handoff] ${id} pressed Done after ${answer.seconds} s; page ${answer.changed ? "changed" : "unchanged, confirmed"}`;
}
