// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A tag or note on a Fleet row's line that is cut with an ellipsis says its full words at the top of its tooltip.
 * One listener per window, so a new tag has it too. It listens on the window in the capture phase: the shared
 * tooltip reads labels from the document's capture phase, and must find the words already there.
 */

/** The name wraps and is never cut; the status has its own tooltip; the two notes with a popup of their own would show two. */
const ITEMS = ".swarm-row-line > :not(.swarm-row-status, .swarm-agent-label, .swarm-agent-icon, .swarm-held, .swarm-mcp-health)";

const installed = new WeakSet<Window>();

const isCut = (el: Element): boolean => [el, ...el.querySelectorAll("*")].some((n) => n.scrollWidth > n.clientWidth);

/** Puts the words of a cut mark first in the label `el` shows, or takes them out again once it is whole. */
function labelWithWords(el: HTMLElement, words: string | null): void {
    const attr = el.hasAttribute("data-hover-tip") ? "data-hover-tip" : "title";
    // An empty title is one the shared tooltip holds while the pointer is on it (title-tooltip.ts).
    const now = el.getAttribute(attr) || (attr === "title" ? (el.dataset.titleTip ?? "") : "");
    const own = now !== "" && now === el.dataset.cutTip ? (el.dataset.ownTip ?? "") : now;
    const next = words === null ? own : own ? `${words}\n${own}` : words;
    if (next === now) return;
    el.dataset.ownTip = own;
    el.dataset.cutTip = next;
    el.setAttribute(attr, next);
}

export function onCutTipPointerOver(e: Event): void {
    const target = e.target instanceof Element ? e.target : null;
    const item = target?.closest<HTMLElement>(ITEMS);
    if (!target || !item) return;
    // The labelled element under the pointer, else the tag (a wrapper may sit around it), else the note itself.
    const labelled = target.closest<HTMLElement>("[title], [data-hover-tip]");
    const mark =
        labelled && item.contains(labelled) ? labelled : (item.querySelector<HTMLElement>(".ui-tag") ?? item);
    // A tag with a detail has a tooltip of its own, which already has the words.
    if (mark.hasAttribute("aria-describedby")) return;
    labelWithWords(mark, isCut(mark) ? (mark.textContent?.trim() ?? "") || null : null);
}

export function installCutTips(win: Window | null | undefined): void {
    if (!win || installed.has(win)) return;
    installed.add(win);
    win.addEventListener("pointerover", onCutTipPointerOver, true);
}
