// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A tag or note on a Fleet row's line that is cut with an ellipsis says its full words at the top of its tooltip.
 * One listener per window, so a new tag has it too. It listens on the window in the capture phase: the shared
 * tooltip reads labels from the document's capture phase, and must find the words already there.
 */

/**
 * The marks only: the name wraps and is never cut; a status has its own tooltip, except where it is itself a tag (a stopped agent);
 * the two notes with a popup of their own open it with their words themselves (swarm-row-notes.tsx).
 */
const ITEMS = [
    ".swarm-row-marks > :not(.swarm-held, .swarm-mcp-health)",
    ".swarm-row-status > .ui-pill",
].join(", ");

const installed = new WeakSet<Window>();

/** A tag's screen-reader word (the seat tag's "Seat") sits in a 1 px box: it is neither cut nor part of what is shown. */
const SPOKEN_ONLY = ".ui-tag-sr";

const isCut = (el: Element): boolean =>
    [el, ...el.querySelectorAll(`*:not(${SPOKEN_ONLY})`)].some((n) => n.scrollWidth > n.clientWidth);

function shownWords(el: Element): string | null {
    const copy = el.cloneNode(true) as Element;
    copy.querySelectorAll(SPOKEN_ONLY).forEach((n) => n.remove());
    return copy.textContent?.trim() || null;
}

/** Puts the words of a cut mark first in the label `el` shows, or takes them out again once it is whole. */
function labelWithWords(el: HTMLElement, words: string | null): void {
    const attr = el.hasAttribute("data-hover-tip") ? "data-hover-tip" : "title";
    // An empty title is one the shared tooltip holds while the pointer is on it (title-tooltip.ts).
    const now = el.getAttribute(attr) || (attr === "title" ? (el.dataset.titleTip ?? "") : "");
    const own = now !== "" && now === el.dataset.cutTip ? (el.dataset.ownTip ?? "") : now;
    // A tooltip that already starts with the words (a seat's does) says them once.
    const next = words === null || own.startsWith(words) ? own : own ? `${words}\n${own}` : words;
    if (next === now) return;
    el.dataset.ownTip = own;
    el.dataset.cutTip = next;
    el.setAttribute(attr, next);
}

export function onCutTipPointerOver(e: Event): void {
    const target = e.target instanceof Element ? e.target : null;
    const item = target?.closest<HTMLElement>(ITEMS);
    if (!target || !item) return;
    // The labelled element under the pointer, else the tag under it, else the first tag (a wrapper may sit around
    // it, and may hold two: a seat and a steward's), else the note itself.
    const labelled = target.closest<HTMLElement>("[title], [data-hover-tip]");
    const tagUnder = target.closest<HTMLElement>(".ui-tag");
    const inItem = (el: HTMLElement | null) => (el && item.contains(el) ? el : null);
    const mark = inItem(labelled) ?? inItem(tagUnder) ?? item.querySelector<HTMLElement>(".ui-tag") ?? item;
    // A tag with a detail has a tooltip of its own, which already has the words.
    if (mark.hasAttribute("aria-describedby")) return;
    labelWithWords(mark, isCut(mark) ? shownWords(mark) : null);
}

export function installCutTips(win: Window | null | undefined): void {
    if (!win || installed.has(win)) return;
    installed.add(win);
    win.addEventListener("pointerover", onCutTipPointerOver, true);
}
