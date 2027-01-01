// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A single pill dragged over a pane's body (`bodyDrop`): the pane's one drop target reads the
 * pointer's zone and gives the header glow where the pill would join and the placement ghost where
 * it would become a pane of its own. The adapter and the zone maths are mocked, as in
 * PaneTabStrip.dropTarget.test.tsx, so the wiring between zone, feedback and drop is what is tested.
 * A tab of this layout is handed to the layout at its first placing sample (pillPlacement.ts, mocked too);
 * the ghost tested here is what a tab from another window tab still gets.
 * docs/specs/SPEC_PANE_TAB_DRAG_BODY_PLACEMENT_AND_EDGE_GLOW_2026_10_29.md §3.1.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const dropTargetCalls: any[] = [];
const payloadCalls: unknown[] = [];
const zone: { current: any } = { current: { kind: "none" } };
const ghostCalls: unknown[][] = [];
const clearCalls: number[] = [];
/** The layout's side (pillPlacement.ts): whether it takes the tab, has the drag now, and lets this pane read the pointer. */
const layout = {
    takes: false,
    placing: false,
    reads: true,
    /** Whether the layout places the tab where it was released; when not, it gives the drag back. */
    drops: true,
    begun: [] as unknown[][],
    registered: [] as unknown[][],
    followed: [] as unknown[][],
    dropped: [] as unknown[][],
};

vi.mock("@atlaskit/pragmatic-drag-and-drop/element/adapter", () => ({
    draggable: () => () => {},
    dropTargetForElements: (config: any) => {
        dropTargetCalls.push(config);
        return () => {};
    },
}));
/** The drag's payload, as the cross-window monitor keeps it. */
const payload: { current: unknown } = { current: null };
vi.mock("@/app/drag/CrossWindowDragMonitor", () => ({
    setCurrentDragPayload: (p: unknown) => {
        payload.current = p;
        payloadCalls.push(p);
    },
    getCurrentDragPayload: () => payload.current,
}));
vi.mock("@/layout/lib/paneBodyDrop", () => ({
    pillZone: () => zone.current,
    showPillGhost: (...args: unknown[]) => ghostCalls.push(args),
    clearPillGhost: () => clearCalls.push(1),
}));

vi.mock("@/layout/lib/pillPlacement", () => ({
    beginPillPlacement: (...args: unknown[]) => {
        layout.begun.push(args);
        return layout.takes;
    },
    panePillZone: () => (layout.reads ? zone.current : { kind: "none" }),
    followPill: (...args: unknown[]) => void layout.followed.push(args),
    dropPill: (...args: unknown[]) => {
        layout.dropped.push(args);
        if (!layout.drops) layout.placing = false;
        return layout.drops;
    },
    registerPillPane: (...args: unknown[]) => {
        layout.registered.push(args);
        return () => {};
    },
}));
vi.mock("@/layout/lib/pillDragState", () => ({ pillPlacingIn: () => layout.placing }));

import { PaneTabStrip } from "./PaneTabStrip";
import { paneTabItemType } from "@/app/drag/drag-types";
import { endDrag } from "@/app/drag/drag-session";
import { resetFlashBudget } from "./drop-blink-clock";
import { beginTabTearOff, endTabTearOff, tabGoneFrom, tabTearOffOfferedIn } from "@/layout/lib/tabTearOff";

afterEach(() => cleanup());
beforeEach(() => {
    endDrag("cancel");
    resetFlashBudget();
    dropTargetCalls.length = 0;
    payloadCalls.length = 0;
    payload.current = null;
    endTabTearOff();
    ghostCalls.length = 0;
    clearCalls.length = 0;
    Object.assign(layout, { takes: false, placing: false, reads: true, drops: true, begun: [], registered: [], followed: [], dropped: [] });
    zone.current = { kind: "none" };
    vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());

interface T {
    id: string;
    label: string;
}

const TABS: T[] = [
    { id: "a", label: "alpha" },
    { id: "b", label: "beta" },
];

function renderPane(opts: { tabs?: T[]; hasBody?: boolean } = {}) {
    const onReceiveForeignTab = vi.fn(() => true);
    const place = vi.fn((_blockId: string, _zone: unknown): string | false => "new-pane");
    const showOverlay = { _set: vi.fn() };
    const model = { showOverlay } as any;
    const result = render(() => (
        <div data-role="pane">
            <div data-role="block-header">
                <div class="block-frame-default-header-tabstrip">
                    <PaneTabStrip
                        tabs={opts.tabs ?? TABS}
                        activeId="a"
                        getId={(t: T) => t.id}
                        getLabel={(t: T) => t.label}
                        onActivate={vi.fn()}
                        paneKey="pane-self"
                        onReceiveForeignTab={onReceiveForeignTab}
                        bodyDrop={{ model, hasBody: () => opts.hasBody ?? true, place }}
                    />
                </div>
            </div>
        </div>
    ));
    const header = result.container.querySelector<HTMLElement>('[data-role="block-header"]')!;
    return { ...result, header, onReceiveForeignTab, place, showOverlay, config: dropTargetCalls[0] };
}

const pill = (extra: Record<string, unknown> = {}) => ({
    source: { data: { type: paneTabItemType, blockId: "dragged", sourceNodeId: "pane-other", ...extra } },
    location: { current: { input: { clientX: 40, clientY: 300 } } },
});

/** Let the 30 ms follow throttle open between two events. */
const later = () => vi.advanceTimersByTime(50);

describe("PaneTabStrip bodyDrop", () => {
    it("a single pill from this very pane is accepted only while another tab stays behind", () => {
        const two = renderPane();
        const own = { source: { data: { type: paneTabItemType, blockId: "a", sourceNodeId: "pane-self" } } };
        expect(two.config.canDrop(own)).toBe(true);
        cleanup();
        dropTargetCalls.length = 0;
        const one = renderPane({ tabs: [TABS[0]] });
        expect(one.config.canDrop(own)).toBe(false);
    });

    it("gives the layout what it needs to read a pointer over this pane", () => {
        const { header, place } = renderPane();
        expect(layout.registered).toHaveLength(1);
        const [, nodeId, pane] = layout.registered[0] as [unknown, string, { headerEl: HTMLElement; place: (id: string, zone: unknown) => unknown }];
        expect(nodeId).toBe("pane-self");
        expect(pane.headerEl).toBe(header);
        pane.place("dragged", { kind: "place", direction: 2, side: "left" });
        expect(place).toHaveBeenCalledWith("dragged", { kind: "place", direction: 2, side: "left" });
    });

    it("hands a tab of this layout over the body's edge to the layout: no ghost of its own, and the overlay is the layout's", () => {
        const { config, showOverlay } = renderPane();
        layout.takes = true;
        zone.current = { kind: "place", direction: 2, side: "left" };

        config.onDragEnter(pill());
        expect(layout.begun).toHaveLength(1);
        expect(layout.begun[0].slice(1)).toEqual(["dragged", { x: 40, y: 300 }]);
        expect(ghostCalls).toHaveLength(0);
        expect(showOverlay._set).not.toHaveBeenCalled();

        // The pointer is on the layout's catcher now, which is how it left this pane.
        layout.placing = true;
        config.onDragLeave();
        expect(clearCalls).toHaveLength(0);
        expect(showOverlay._set).not.toHaveBeenCalled();
    });

    it("passes its samples to the layout while the layout has the drag and the catcher has had no event yet", () => {
        const { config, header } = renderPane();
        layout.takes = true;
        zone.current = { kind: "place", direction: 2, side: "left" };
        config.onDragEnter(pill());
        layout.placing = true;

        zone.current = { kind: "join" };
        later();
        config.onDrag(pill());

        expect(layout.followed).toHaveLength(1);
        expect(layout.followed[0].slice(1)).toEqual([{ x: 40, y: 300 }]);
        // The layout still has the drag: this pane shows nothing of its own.
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
    });

    it("a quick release that comes to this pane while the layout has the drag is the layout's drop", () => {
        const { config, place, onReceiveForeignTab } = renderPane();
        layout.takes = true;
        zone.current = { kind: "place", direction: 2, side: "left" };
        config.onDragEnter(pill());
        layout.placing = true;

        config.onDrop(pill());
        vi.runAllTimers();

        expect(layout.dropped).toHaveLength(1);
        expect(layout.dropped[0].slice(1)).toEqual([{ x: 40, y: 300 }]);
        // The layout commits it: not placed a second time from here, and not joined.
        expect(place).not.toHaveBeenCalled();
        expect(onReceiveForeignTab).not.toHaveBeenCalled();
    });

    it("and is this pane's when the layout places nothing there: released over the middle, the tab joins", () => {
        const { config, place, onReceiveForeignTab } = renderPane();
        layout.takes = true;
        zone.current = { kind: "place", direction: 2, side: "left" };
        config.onDragEnter(pill());
        layout.placing = true;
        layout.drops = false;

        zone.current = { kind: "join" };
        config.onDrop(pill());
        vi.runAllTimers();

        expect(layout.dropped).toHaveLength(1);
        expect(place).not.toHaveBeenCalled();
        expect(onReceiveForeignTab).toHaveBeenCalledTimes(1);
    });

    it("does not read the pointer while it is not the pane that stands there: no glow, no ghost, no drop", () => {
        const { config, header, place, onReceiveForeignTab } = renderPane();
        layout.reads = false;
        zone.current = { kind: "join" };

        config.onDragEnter(pill());
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
        expect(layout.begun).toHaveLength(0);

        config.onDrop(pill());
        vi.runAllTimers();
        expect(place).not.toHaveBeenCalled();
        expect(onReceiveForeignTab).not.toHaveBeenCalled();
    });

    it("a pill over the body's edge shows the ghost, brings the overlay on screen, and does not glow the header", () => {
        const { config, header, showOverlay } = renderPane();
        zone.current = { kind: "place", direction: 2, side: "left" };

        config.onDragEnter(pill());

        expect(ghostCalls).toHaveLength(1);
        expect(showOverlay._set).toHaveBeenCalledWith(true);
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
    });

    it("the same direction held does not show the ghost again; a new one does", () => {
        const { config } = renderPane();
        zone.current = { kind: "place", direction: 2, side: "left" };
        config.onDragEnter(pill());
        later();
        config.onDrag(pill());
        expect(ghostCalls).toHaveLength(1);

        zone.current = { kind: "place", direction: 1, side: "right" };
        later();
        config.onDrag(pill());
        expect(ghostCalls).toHaveLength(2);
    });

    it("moving from the edge to the middle of the body takes the ghost down and does not flash the header", () => {
        const { config, header } = renderPane();
        zone.current = { kind: "place", direction: 2, side: "left" };
        config.onDragEnter(pill());

        zone.current = { kind: "join" };
        later();
        config.onDrag(pill()); // the pointer is at y 300: over the body, the header's box is elsewhere

        expect(clearCalls).toHaveLength(1);
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
    });

    it("keeps the header unflashed while the pointer moves between header and body", () => {
        const { config, header } = renderPane();
        // The header's box is where the pointer is (x 40, y 300): the tab's own place.
        header.getBoundingClientRect = () => ({ left: 0, top: 280, right: 400, bottom: 320, width: 400, height: 40, x: 0, y: 280, toJSON: () => ({}) });
        zone.current = { kind: "join" };
        config.onDragEnter(pill());
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);

        // The pointer leaves the header for the body: the incoming pill ends, and the join shows none.
        header.getBoundingClientRect = () => ({ left: 0, top: 0, right: 400, bottom: 40, width: 400, height: 40, x: 0, y: 0, toJSON: () => ({}) });
        later();
        config.onDrag(pill());
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
    });

    it("leaving takes the ghost and the overlay down", () => {
        const { config, showOverlay } = renderPane();
        zone.current = { kind: "place", direction: 2, side: "left" };
        config.onDragEnter(pill());

        config.onDragLeave();

        expect(clearCalls).toHaveLength(1);
        expect(showOverlay._set).toHaveBeenLastCalledWith(false);
    });

    it("dropping on a place zone splits the tab out on that side, next task, and does not join", () => {
        const { config, place, onReceiveForeignTab } = renderPane();
        zone.current = { kind: "place", direction: 2, side: "left" };
        config.onDragEnter(pill());

        config.onDrop(pill());
        expect(payloadCalls).toEqual([null]);
        expect(place).not.toHaveBeenCalled();
        vi.runAllTimers();

        expect(place).toHaveBeenCalledWith("dragged", { kind: "place", direction: 2, side: "left" });
        expect(onReceiveForeignTab).not.toHaveBeenCalled();
    });

    it("takes a release the layout's catcher passes on as its own drop: the tab joins", () => {
        const { place, onReceiveForeignTab } = renderPane();
        const [, , pane] = layout.registered[0] as [unknown, string, { release: (drop: unknown) => void }];
        zone.current = { kind: "join" };

        pane.release(pill());
        vi.runAllTimers();

        expect(payloadCalls).toEqual([null]);
        expect(onReceiveForeignTab).toHaveBeenCalledWith("dragged");
        expect(place).not.toHaveBeenCalled();
    });

    it("and refuses it under its own rule: this pane's only tab cannot be dropped on it", () => {
        const { onReceiveForeignTab } = renderPane({ tabs: [TABS[0]] });
        const [, , pane] = layout.registered[0] as [unknown, string, { release: (drop: unknown) => void }];
        zone.current = { kind: "join" };

        pane.release(pill({ blockId: "a", sourceNodeId: "pane-self" }));
        vi.runAllTimers();

        expect(payloadCalls).toEqual([]);
        expect(onReceiveForeignTab).not.toHaveBeenCalled();
    });

    it("dropping on a join zone joins the pane's tabs, as before", () => {
        const { config, place, onReceiveForeignTab } = renderPane();
        zone.current = { kind: "join" };
        config.onDragEnter(pill());

        config.onDrop(pill());
        vi.runAllTimers();

        expect(onReceiveForeignTab).toHaveBeenCalledWith("dragged");
        expect(place).not.toHaveBeenCalled();
    });

    it("dropping over another pane's body where nothing takes the pill docks nothing and is no tear-off either", () => {
        const { config, place, onReceiveForeignTab } = renderPane();
        zone.current = { kind: "none" };
        config.onDragEnter(pill());

        config.onDrop(pill());
        vi.runAllTimers();

        // The drag's payload is cleared: the monitor does not take the release for a tear-off.
        expect(payloadCalls).toEqual([null]);
        expect(place).not.toHaveBeenCalled();
        expect(onReceiveForeignTab).not.toHaveBeenCalled();
    });

    it("several tabs dragged together join by the header, with no ghost, and nothing joins over the body", () => {
        const { config, header, onReceiveForeignTab } = renderPane();
        zone.current = { kind: "place", direction: 2, side: "left" };
        const many = pill({ blockIds: ["dragged", "other"] });

        // Over the body (the pointer is at y 300, the header's box is elsewhere): no flash, and a release docks nothing.
        config.onDragEnter(many);
        later();
        config.onDrag(many);
        expect(ghostCalls).toHaveLength(0);
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
        config.onDrop(many);
        vi.runAllTimers();
        expect(onReceiveForeignTab).not.toHaveBeenCalled();

        // Over the header: the incoming pill remains unflashed, and a release joins.
        header.getBoundingClientRect = () => ({ left: 0, top: 280, right: 400, bottom: 320, width: 400, height: 40, x: 0, y: 280, toJSON: () => ({}) });
        config.onDragEnter(many);
        later();
        config.onDrag(many);
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
        config.onDrop(many);
        vi.runAllTimers();
        expect(onReceiveForeignTab).toHaveBeenCalledWith("dragged");
    });

    /** Tab "a" of this pane, dragged over this pane's own body. */
    const ownTab = () => pill({ blockId: "a", sourceNodeId: "pane-self" });
    const ownPayload = { kind: "pane-tab", blockId: "a", sourceNodeId: "pane-self", sourceTabId: "wtab" };

    it("places nothing for its own tab while the tab's place offers the tear-off, and a release there tears it off", () => {
        const { config, place, showOverlay } = renderPane();
        const model = (layout.registered[0] as [unknown])[0] as any;
        beginTabTearOff(model, "a", "pane-self");
        payload.current = ownPayload;
        layout.takes = true;
        // The body's edge, where the tab would otherwise be placed beside its own pane.
        zone.current = { kind: "place", direction: 2, side: "left" };

        config.onDragStart(ownTab());
        later();
        config.onDrag(ownTab());
        expect(layout.begun).toHaveLength(0);
        expect(ghostCalls).toHaveLength(0);
        expect(showOverlay._set).not.toHaveBeenCalledWith(true);
        expect(tabTearOffOfferedIn(model, "pane-self")).toBe(true);

        config.onDrop(ownTab());
        // Kept for the monitor, marked: it tears the tab off where the pointer is.
        expect(payload.current).toEqual({ ...ownPayload, selfRelease: true });
        // The red is over and the pane shows the tab gone until the tear-off is done.
        expect(tabTearOffOfferedIn(model, "pane-self")).toBe(false);
        expect(tabGoneFrom(model, "pane-self")).toBe("a");
        vi.runAllTimers();
        expect(place).not.toHaveBeenCalled();
        // A tear-off that never came: the tab is back in its pane.
        expect(tabGoneFrom(model, "pane-self")).toBeUndefined();
    });

    it("a release over its own header while the place offers the tear-off is the strip's, not a tear-off", () => {
        const { config, header } = renderPane();
        const model = (layout.registered[0] as [unknown])[0] as any;
        beginTabTearOff(model, "a", "pane-self");
        payload.current = ownPayload;
        header.getBoundingClientRect = () => ({ left: 0, top: 0, right: 400, bottom: 320, width: 400, height: 320, x: 0, y: 0, toJSON: () => ({}) });

        config.onDragStart(ownTab());
        config.onDrop(ownTab());
        vi.runAllTimers();
        expect(payload.current).toEqual(ownPayload);
    });

    it("another pane taking the tab ends the offer in the pane it came from", () => {
        const { config } = renderPane();
        const model = (layout.registered[0] as [unknown])[0] as any;
        // The tab comes from another pane of this layout. Over this pane where nothing takes it, the offer stays.
        beginTabTearOff(model, "dragged", "pane-other");
        layout.reads = false;
        config.onDragEnter(pill());
        expect(tabTearOffOfferedIn(model, "pane-other")).toBe(true);
        // This pane would take it as a tab.
        layout.reads = true;
        zone.current = { kind: "join" };
        later();
        config.onDrag(pill());
        expect(tabTearOffOfferedIn(model, "pane-other")).toBe(false);
        expect(tabGoneFrom(model, "pane-other")).toBe("dragged");
    });

    it("its own pane places the tab once the tab has left it, and a release in its middle then does nothing", async () => {
        const { tabTearOffShown } = await import("@/layout/lib/tabTearOff");
        const { config } = renderPane();
        const model = (layout.registered[0] as [unknown])[0] as any;
        beginTabTearOff(model, "a", "pane-self");
        payload.current = ownPayload;
        tabTearOffShown();
        layout.takes = true;
        zone.current = { kind: "place", direction: 2, side: "left" };
        config.onDragEnter(ownTab());
        expect(layout.begun).toHaveLength(1);

        zone.current = { kind: "none" };
        config.onDrop(ownTab());
        vi.runAllTimers();
        expect(payload.current).toEqual(ownPayload);
    });
});
