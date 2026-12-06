// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The small panels attached to a pane (the size tag, and the others the spec lists in section 7), by block id. A
 * panel registers its anchor, size and inset here while it is shown; whatever places the pane's native page reads
 * `panelsFor` and `stripCssFor` to leave the panel room (or, when the host can cut a hole, to cut it). Nothing in
 * here knows a platform: which strategy applies is `panePanelMode()` (pane-backend.ts).
 */

import { stripCss, type PanelAnchor, type PanelSize } from "./anchor-rect";

export interface PanePanelSpec {
    anchor: PanelAnchor;
    /** The panel's size in CSS px. */
    size: PanelSize;
    /** Its distance from the two edges of its corner, in CSS px. */
    inset: number;
}

/** CSS px of the pane's background left between the panel and the page's edge, where the page stops short. */
export const PANEL_CLEARANCE_CSS = 3;

/** The strip a pane's page leaves at the bottom for the size tag before the tag has registered (it mounts a moment
 *  after a drag begins): its inset (8), height (about 21) and clearance. */
export const DEFAULT_STRIP_CSS = 32;

const byBlock = new Map<string, Map<string, PanePanelSpec>>();

/** Register (or replace) the panel `panelId` of a pane; `null` removes it. */
export function setPanePanel(blockId: string, panelId: string, spec: PanePanelSpec | null): void {
    let panels = byBlock.get(blockId);
    if (!spec) {
        panels?.delete(panelId);
        if (panels && panels.size === 0) byBlock.delete(blockId);
        return;
    }
    if (!panels) byBlock.set(blockId, (panels = new Map()));
    panels.set(panelId, spec);
}

/** The panels of a pane, in no particular order. */
export function panelsFor(blockId: string): PanePanelSpec[] {
    return [...(byBlock.get(blockId)?.values() ?? [])];
}

/** The strip (CSS px) a pane's page leaves free at its bottom for the panels attached there: the tallest one's
 *  height plus its inset plus the clearance; 0 when no panel is at the bottom. */
export function stripCssFor(blockId: string): number {
    return Math.max(0, ...panelsFor(blockId).map((p) => stripCss(p.anchor, p.size, p.inset, PANEL_CLEARANCE_CSS)));
}

/** For tests: forget every panel. */
export function clearPanePanels(): void {
    byBlock.clear();
}
