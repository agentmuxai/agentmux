// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How wide the backend status panel (BackendStatus) is, in the panel body's own
 * chrome-zoom pixels (task #49812).
 *
 * The panel carries the health notices (HealthNotices), whose sentences are
 * long: at the old 260 px they wrapped into a column of short lines. It is now
 * 1.5x that, and never wider than the window leaves it at the current chrome
 * zoom, so it is never cut off at either edge.
 */

/** The panel's old fixed width, in body pixels. */
const OLD_PANEL_WIDTH = 260;

/** A ceiling: the panel stays a panel beside the status bar, not a dialog, however wide the window is. */
export const PANEL_MAX_WIDTH = 480;

/** The width the panel prefers: 1.5x the old one, under the ceiling. */
export const PANEL_WIDTH = Math.min(Math.round(OLD_PANEL_WIDTH * 1.5), PANEL_MAX_WIDTH);

/** The room kept clear at each window edge, in screen pixels (AnchoredPopover's gutter). */
export const WINDOW_GUTTER = 8;

/**
 * The panel's width in the body's own (chrome-zoom) pixels: {@link PANEL_WIDTH},
 * or less when the window cannot give it (a narrow window or a high chrome
 * zoom), so the panel never runs past a window edge.
 */
export function backendPanelWidth(zoom: number, windowWidth: number): number {
    const safeZoom = zoom > 0 ? zoom : 1;
    const room = Math.floor((windowWidth - 2 * WINDOW_GUTTER) / safeZoom);
    return Math.max(1, Math.min(PANEL_WIDTH, room));
}
