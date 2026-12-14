// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { resolveDisplayedTabId, tabContainerVisibility } from "./window-tab-visibility";

describe("tabContainerVisibility", () => {
    it("by default skips an inactive tab's layout with content-visibility", () => {
        expect(tabContainerVisibility(false, false, false)).toEqual({
            "content-visibility": "hidden",
            visibility: null,
            opacity: null,
            "pointer-events": "none",
            "z-index": null,
            "clip-path": null,
            hiddenLaidOut: false,
            ariaHidden: false,
        });
    });

    it("kept laid out, hides an inactive tab with opacity and keeps it laid out", () => {
        expect(tabContainerVisibility(false, true, false)).toEqual({
            "content-visibility": "visible",
            // No inherited property changes between shown and hidden: flipping `visibility` or `pointer-events` on the
            // container restyled every element in the tab (570 to 750 ms of a 20-pane tab's switch).
            visibility: null,
            // Nothing inside can paint through (a `visibility` transition would).
            opacity: "0",
            "pointer-events": "auto",
            "z-index": null,
            "clip-path": "inset(100%)",
            hiddenLaidOut: true,
            // No focus, no clicks, out of the accessibility tree.
            ariaHidden: true,
        });
    });

    it("changes no inherited property between a tab kept laid out being shown and hidden", () => {
        const shown = tabContainerVisibility(true, true, false);
        for (const hidden of [tabContainerVisibility(false, true, false), tabContainerVisibility(false, true, false, true), tabContainerVisibility(false, true, false, false, true)]) {
            expect(hidden.visibility).toBe(shown.visibility);
            expect(hidden["pointer-events"]).toBe(shown["pointer-events"]);
            expect(hidden.ariaHidden).toBe(true);
        }
        expect(shown.ariaHidden).toBe(false);
        expect(shown["clip-path"]).toBeNull();
    });

    it("shows the displayed tab the same way in both modes", () => {
        for (const keep of [false, true]) {
            expect(tabContainerVisibility(true, keep, false)).toEqual({
                "content-visibility": "visible",
                visibility: null,
                opacity: null,
                "pointer-events": "auto",
                "z-index": "1",
                "clip-path": null,
                hiddenLaidOut: false,
                ariaHidden: false,
            });
        }
    });

    // ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md §7: the tab just switched
    // away from hides by opacity alone, under the displayed one, so the switch's
    // frame doesn't also restyle everything in it.
    it("skips a leaving tab's rendering with content-visibility, under the displayed tab", () => {
        expect(tabContainerVisibility(false, true, false, true)).toEqual({
            "content-visibility": "hidden",
            visibility: null,
            opacity: "0",
            "pointer-events": "auto",
            "z-index": null,
            "clip-path": "inset(100%)",
            hiddenLaidOut: true,
            ariaHidden: true,
        });
        expect(tabContainerVisibility(true, true, false, false)["z-index"]).toBe("1");
    });

    it("ignores `leaving` when inactive tabs aren't kept laid out", () => {
        expect(tabContainerVisibility(false, false, false, true)).toEqual(tabContainerVisibility(false, false, false));
    });

    // ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md: during a window resize a
    // hidden tab kept laid out skips layout, and is still hidden the same way.
    it("skips a hidden laid-out tab's layout while layout is deferred", () => {
        expect(tabContainerVisibility(false, true, false, false, true)).toEqual({
            ...tabContainerVisibility(false, true, false),
            "content-visibility": "hidden",
        });
    });

    it("never defers the displayed tab's layout", () => {
        for (const keep of [false, true]) {
            expect(tabContainerVisibility(true, keep, false, false, true)["content-visibility"]).toBe("visible");
        }
    });

    it("changes nothing when inactive tabs aren't kept laid out", () => {
        expect(tabContainerVisibility(false, false, false, false, true)).toEqual(tabContainerVisibility(false, false, false));
    });

    it("lets the reveal gate hide the displayed tab in both modes", () => {
        for (const keep of [false, true]) {
            const v = tabContainerVisibility(true, keep, true);
            expect(v.visibility).toBe("hidden");
            expect(v.hiddenLaidOut).toBe(false);
        }
    });
});

// ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md §5.2 and
// SPEC_INSTANT_TAB_SWITCH_FEEDBACK_2026_12_03.md §4.1: a destination, warm or
// cold, shows from the switch intent, before the round trip.
describe("resolveDisplayedTabId", () => {
    const base = {
        committed: "a",
        intent: "b" as string | null,
        tabIds: ["a", "b", "c"],
        keepLaidOut: true,
    };

    it("shows a destination before the backend commits it", () => {
        expect(resolveDisplayedTabId(base)).toBe("b");
    });

    it("waits for the backend with no switch in flight, or once it has caught up", () => {
        expect(resolveDisplayedTabId({ ...base, intent: null })).toBe("a");
        expect(resolveDisplayedTabId({ ...base, committed: "b" })).toBe("b");
    });

    it("shows a tab never shown yet too: its shells draw at once and its bodies follow", () => {
        expect(resolveDisplayedTabId({ ...base, intent: "c" })).toBe("c");
    });

    it("waits with the setting off: hidden tabs are not kept laid out", () => {
        expect(resolveDisplayedTabId({ ...base, keepLaidOut: false })).toBe("a");
    });

    it("ignores an intent for a tab this window no longer has", () => {
        expect(resolveDisplayedTabId({ ...base, intent: "gone" })).toBe("a");
    });
});
