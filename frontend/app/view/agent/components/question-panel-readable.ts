// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether the person can read what the automatic pick would answer: the first question and its recommended
 * option(s), without scrolling. The panel's timer runs only while this holds, so a pane too small to show them
 * never answers a question nobody saw.
 *
 * A panel that isn't on screen (a hidden pane tab, a background window tab) counts as readable: its question is
 * answered on time, so it never stalls work (docs/analysis/RCA_QUESTION_TIMEOUT_DOES_NOT_FIRE_IN_HIDDEN_PANES_2026_10_17.md).
 *
 * `fromTop` asks the same of the card before any scrolling.
 *
 * Imports nothing: the layout test runs these functions' own source in a real browser.
 */
export function questionReadable(panel: HTMLElement | undefined, fromTop = false): boolean {
    if (!panel || !panel.isConnected) return true;
    if (panel.checkVisibility && !panel.checkVisibility({ visibilityProperty: true })) return true;
    const box = panel.getBoundingClientRect();
    if (box.width === 0) return true;

    // What of the panel is on screen: cut by every ancestor that clips or scrolls, and by the header above and
    // the pinned answers below, which cover what scrolls under them.
    let top = box.top;
    let bottom = box.bottom;
    // How far the text has been scrolled up, added back when asking about the card from its top.
    let scrolled = fromTop ? panel.scrollTop : 0;
    for (let p = panel.parentElement; p; p = p.parentElement) {
        if (fromTop) scrolled += p.scrollTop;
        if (getComputedStyle(p).overflowY === "visible") continue;
        const clip = p.getBoundingClientRect();
        top = Math.max(top, clip.top);
        bottom = Math.min(bottom, clip.bottom);
    }
    const header = panel.querySelector(".agent-question-panel-header");
    if (header) top = Math.max(top, header.getBoundingClientRect().bottom);
    const actions = panel.querySelector(".agent-question-panel-actions");
    if (actions) bottom = Math.min(bottom, actions.getBoundingClientRect().top);

    const first = panel.querySelector(".agent-question-panel-q");
    if (!first) return true;
    const needed = first.querySelectorAll(
        ".agent-question-panel-q-prompt, .agent-question-panel-option--recommended .agent-question-panel-option-label"
    );
    return Array.from(needed).every((el) => {
        const r = el.getBoundingClientRect();
        return r.top + scrolled >= top - 1 && r.bottom + scrolled <= bottom + 1;
    });
}

/**
 * Draws the compact card (`data-short`) when the full one doesn't show what has to be read, then says whether the
 * card drawn can be read as it is scrolled now. The full card is tried every time, so it comes back when it fits.
 */
export function fitQuestion(panel: HTMLElement | undefined): boolean {
    if (!panel) return true;
    panel.removeAttribute("data-short");
    if (!questionReadable(panel, true)) panel.setAttribute("data-short", "");
    return questionReadable(panel);
}
