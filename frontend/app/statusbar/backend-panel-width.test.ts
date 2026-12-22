// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { backendPanelWidth, PANEL_MAX_WIDTH, PANEL_WIDTH, WINDOW_GUTTER } from "./backend-panel-width";

describe("backendPanelWidth", () => {
    it("prefers 1.5x the old 260 px panel, under the ceiling", () => {
        expect(PANEL_WIDTH).toBe(390);
        expect(PANEL_WIDTH).toBeLessThanOrEqual(PANEL_MAX_WIDTH);
        expect(backendPanelWidth(1, 1500)).toBe(PANEL_WIDTH);
    });

    it("counts the body's own pixels at a chrome zoom: the same window fits a zoomed panel", () => {
        // 900 screen px at 150% is 600 body px, less the edge gutter: 390 still fits.
        expect(backendPanelWidth(1.5, 900)).toBe(PANEL_WIDTH);
        // 500 screen px at 150% is 333 body px, less the gutter: the panel takes what is there.
        expect(backendPanelWidth(1.5, 500)).toBe(322);
    });

    it("never runs past the window edges, at any zoom", () => {
        for (const zoom of [0.5, 1, 1.25, 1.5, 2]) {
            for (const width of [240, 380, 620, 900, 1500, 3000]) {
                const panel = backendPanelWidth(zoom, width);
                // The panel, scaled by the zoom, plus a gutter on both sides: inside the window.
                expect(Math.ceil(panel * zoom) + 2 * WINDOW_GUTTER).toBeLessThanOrEqual(width);
                expect(panel).toBeGreaterThan(0);
            }
        }
    });

    it("keeps a usable width in a window too narrow for it, and a positive one always", () => {
        expect(backendPanelWidth(1, 240)).toBe(224);
        expect(backendPanelWidth(2, 300)).toBe(142);
        expect(backendPanelWidth(1, 0)).toBe(1);
        expect(backendPanelWidth(0, 1000)).toBe(PANEL_WIDTH);
    });
});
