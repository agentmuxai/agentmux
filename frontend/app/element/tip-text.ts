// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The text of a hover tip with two parts: a title line, a blank line, then the explanation.
//
//     tip("Pin to window\n\nKeep this pane on screen, where it is, in every tab")
//
// The tooltip shows the title bold, at the larger size, and the explanation a step smaller in the secondary
// colour (`.tip-title`, `.tip-body`: anchored-popover.scss). A tip without a blank line is one plain line of
// text, as before. The accessible label keeps the whole text.

/** The two parts of a tip written as "title, blank line, explanation"; null for any other text. */
export function splitTip(text: string): { title: string; body: string } | null {
    const at = text.indexOf("\n\n");
    if (at <= 0) return null;
    const title = text.slice(0, at).trim();
    const body = text.slice(at + 2).trim();
    return title && body ? { title, body } : null;
}

/** Put `text` in a tooltip panel: two parts when it has them, else the one plain text. */
export function renderTipText(panel: HTMLElement, text: string): void {
    if (panel.getAttribute("data-tip-text") === text) return;
    panel.setAttribute("data-tip-text", text);
    const parts = splitTip(text);
    if (!parts) {
        panel.textContent = text;
        return;
    }
    const doc = panel.ownerDocument;
    const title = doc.createElement("div");
    title.className = "tip-title";
    title.textContent = parts.title;
    const body = doc.createElement("div");
    body.className = "tip-body";
    body.textContent = parts.body;
    panel.replaceChildren(title, body);
}
