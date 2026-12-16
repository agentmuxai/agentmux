// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Glyphs for the pane header's controls that Font Awesome Free has no icon for.
 * SPEC_PANE_CONTROLS_TILED_RESTORE_ICON_AND_MINIMIZE_FROM_MAXIMIZED_2026_10_12.md §4.
 *
 * Passed as an `IconButtonDecl.icon` (IconButton renders a non-string icon as
 * is). They draw with `currentColor`, so the button's colour and hover rules
 * apply, and fill an 18px box (1em at the header's 18px font-size) so they sit
 * on the same line as the font icons beside them.
 */

import { type JSX } from "solid-js";

/**
 * Restore, for a tiled layout: a frame split into tiles with this pane's tile
 * filled. AgentMux panes never overlap, so the two-overlapping-windows
 * `window-restore` was wrong for "put this pane back in its tile"; it stays
 * where a real second window is meant (New Window, browser pop-out).
 *
 * Ink is 17.7 × 15.7px, centred (y 1.15 → 16.85): the same extent as
 * `regular@window-maximize` beside it. The stroke is 1.36px (80% of Free
 * regular's ~1.7px), so the frame is 0.85px in from the box edge.
 */
export const PaneRestoreGlyph = (): JSX.Element => (
    <svg
        class="pane-control-glyph pane-restore-glyph"
        viewBox="0 0 18 18"
        width="1em"
        height="1em"
        fill="none"
        stroke="currentColor"
        stroke-width="1.36"
        stroke-linecap="butt"
        stroke-linejoin="miter"
        aria-hidden="true"
        data-testid="pane-restore-glyph"
    >
        <rect x="0.85" y="1.83" width="16.3" height="14.34" />
        <path d="M10.5 1.83L10.5 16.17" />
        <path d="M10.5 9L17.15 9" />
        <rect x="1.93" y="2.91" width="7.5" height="12.18" fill="currentColor" stroke="none" />
    </svg>
);

/**
 * Restore down, for a MAXIMIZED FLOATING window: two overlapping windows with hard corners, the back one
 * showing only its top and right edges, the front one drawn whole. Clicking it returns the floater to an
 * ordinary floating window, which is what this picture means; the tile glyph (`PaneRestoreGlyph`) stays
 * for putting a pane back in its tile and for Redock. Same 17.7 x 15.7px ink as `PaneMaximizeGlyph`, with
 * the same heavier top edges, so the pair match.
 */
export const PaneRestoreDownGlyph = (): JSX.Element => (
    <svg
        class="pane-control-glyph pane-restore-down-glyph"
        viewBox="0 0 18 18"
        width="1em"
        height="1em"
        fill="none"
        stroke="currentColor"
        stroke-width="1.36"
        stroke-linecap="butt"
        stroke-linejoin="miter"
        aria-hidden="true"
        data-testid="pane-restore-down-glyph"
    >
        <path d="M5.9 5V2.35" />
        <path d="M17.15 2.35V11.5H12.4" />
        <path d="M5.9 2.35H17.15" stroke-width="2.4" />
        <path d="M0.85 6.9V16.17H11.35V6.9" />
        <path d="M0.85 6.9H11.35" stroke-width="2.4" />
    </svg>
);
/**
 * Maximize: a frame with hard corners and a heavier top edge, on the same 17.7 x 15.7px ink as `regular@window-maximize`
 * (whose frame is rounded). Mitred joins and butt caps, so every corner is square.
 */
export const PaneMaximizeGlyph = (): JSX.Element => (
    <svg
        class="pane-control-glyph pane-maximize-glyph"
        viewBox="0 0 18 18"
        width="1em"
        height="1em"
        fill="none"
        stroke="currentColor"
        stroke-width="1.36"
        stroke-linecap="butt"
        stroke-linejoin="miter"
        aria-hidden="true"
        data-testid="pane-maximize-glyph"
    >
        <rect x="0.85" y="1.83" width="16.3" height="14.34" />
        <path d="M0.85 4.6L17.15 4.6" stroke-width="2.4" />
    </svg>
);
