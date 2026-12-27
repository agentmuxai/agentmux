// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import { createRoot, createSignal } from "solid-js";
import {
    GUIDE_GRACE_MS,
    guideSpots,
    withWideSpots,
    wideZoneAt,
    wideGuideSpots,
    activeFor,
    spotAt,
    guideIn,
    showGuide,
    markGuideActive,
    hideGuide,
    hideAllGuides,
    onGuidesShown,
    type GuideSpot,
} from "./dropGuides";
import { DropDirection } from "./types";
import type { DropOption } from "./dropOptions";
import { LayoutModel } from "./layoutModel";
import type { SignalAtom } from "@/util/util";

const layoutSignals = new Map<string, SignalAtom<LayoutState>>();

vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: { rpcCall: async () => ({ applied: true, version: Number.MAX_SAFE_INTEGER }) },
}));

vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (_otype: string, oid: string) => oid,
        getMuxObjectAtom: (oid: string) => {
            if (!layoutSignals.has(oid)) {
                const [get, set] = createSignal<LayoutState>({ otype: "layout", oid, version: 1, meta: {} } as LayoutState);
                const atom = () => get();
                (atom as any)._set = set;
                layoutSignals.set(oid, atom as unknown as SignalAtom<LayoutState>);
            }
            return layoutSignals.get(oid);
        },
        getObjectValue: () => undefined,
        setObjectValue: () => {},
    },
    getSettingsKeyAtom: () => createSignal(0.75)[0],
    globalStore: { get: () => undefined, set: () => {} },
}));

vi.mock("@/app/store/focusManager", () => ({
    focusManager: {
        requestNodeFocus: () => {},
        refocusNode: () => {},
        claimFocusOnMount: () => {},
        ensureSelectionFocused: () => {},
    },
}));

function makeMockLayoutModelWithLeafs(panes: { id: string; rect: Dimensions }[]) {
    const tabAtom = () => ({ id: "tab-1" }) as any;
    const model = new LayoutModel(tabAtom, (() => null) as any);
    const bounds = {
        width: Math.max(...panes.map((p) => p.rect.left + p.rect.width)),
        height: Math.max(...panes.map((p) => p.rect.top + p.rect.height)),
    };

    model.displayContainerRef.current = {
        getBoundingClientRect: () => ({
            top: 0,
            left: 0,
            width: bounds.width,
            height: bounds.height,
            right: bounds.width,
            bottom: bounds.height,
            x: 0,
            y: 0,
            toJSON: () => {},
        }),
    } as any;

    model.setter(
        model.leafs,
        panes.map((p) => ({ id: p.id, size: 10, data: { blockId: p.id } })) as any
    );
    const addlProps: Record<string, any> = {};
    for (const p of panes) {
        addlProps[p.id] = { rect: p.rect };
    }
    model.setter(model.additionalProps, addlProps);

    return model;
}

describe("dropGuides", () => {
    beforeEach(() => {
        vi.useFakeTimers();
        hideAllGuides();
    });

    afterEach(() => {
        hideAllGuides();
        vi.restoreAllMocks();
        vi.useRealTimers();
    });

    describe("guideSpots", () => {
        const standardOptions: DropOption[] = [
            { direction: DropDirection.Center, join: true },
            { direction: DropDirection.Top },
            { direction: DropDirection.Bottom },
            { direction: DropDirection.Left },
            { direction: DropDirection.Right },
        ];

        const targetRect: Dimensions = { top: 100, left: 100, width: 600, height: 400 };
        const layoutPanes = [{ id: "target", rect: targetRect }];

        it("places standard compass spots centered over the hovered pane", () => {
            const spots = guideSpots(targetRect, "target", standardOptions, layoutPanes);

            expect(spots.length).toBe(5);

            const center = spots.find((s) => s.direction === DropDirection.Center)!;
            const top = spots.find((s) => s.direction === DropDirection.Top)!;
            const bottom = spots.find((s) => s.direction === DropDirection.Bottom)!;
            const left = spots.find((s) => s.direction === DropDirection.Left)!;
            const right = spots.find((s) => s.direction === DropDirection.Right)!;

            // Center spot should be at the exact center of targetRect (left + width/2, top + height/2)
            expect(center.x).toBe(100 + 300);
            expect(center.y).toBe(100 + 200);
            expect(center.join).toBe(true);

            // Symmetrical offsets for compass directions
            expect(top.x).toBe(center.x);
            expect(top.y).toBeLessThan(center.y);

            expect(bottom.x).toBe(center.x);
            expect(bottom.y).toBeGreaterThan(center.y);

            expect(left.y).toBe(center.y);
            expect(left.x).toBeLessThan(center.x);

            expect(right.y).toBe(center.y);
            expect(right.x).toBeGreaterThan(center.x);
        });

        it("sizes spots proportionally within minimum and maximum bounds", () => {
            // Very large pane (2000x2000): spot width capped at SPOT_W_MAX (180)
            const largeRect: Dimensions = { top: 0, left: 0, width: 2000, height: 2000 };
            const largeSpots = guideSpots(largeRect, "large", standardOptions, [{ id: "large", rect: largeRect }]);
            expect(largeSpots[0].width).toBeLessThanOrEqual(180);

            // Small pane (150x150): spot width floored at SPOT_W_MIN (28)
            const smallRect: Dimensions = { top: 0, left: 0, width: 150, height: 150 };
            const smallSpots = guideSpots(smallRect, "small", standardOptions, [{ id: "small", rect: smallRect }]);
            expect(smallSpots[0].width).toBeGreaterThanOrEqual(28);
        });

        it("includes outer spots when pane has sufficient room", () => {
            const optionsWithOuter: DropOption[] = [
                ...standardOptions,
                { direction: DropDirection.OuterLeft },
                { direction: DropDirection.OuterRight },
            ];

            const wideRect: Dimensions = { top: 0, left: 0, width: 1000, height: 600 };
            const spots = guideSpots(wideRect, "wide", optionsWithOuter, [{ id: "wide", rect: wideRect }]);

            const outerLeft = spots.find((s) => s.direction === DropDirection.OuterLeft);
            const outerRight = spots.find((s) => s.direction === DropDirection.OuterRight);

            expect(outerLeft).toBeDefined();
            expect(outerRight).toBeDefined();
            expect(outerLeft!.x).toBeLessThan(spots.find((s) => s.direction === DropDirection.Left)!.x);
            expect(outerRight!.x).toBeGreaterThan(spots.find((s) => s.direction === DropDirection.Right)!.x);
        });

        it("generates correct future layout pictures in panes", () => {
            const optionsWithFuture: DropOption[] = [
                {
                    direction: DropDirection.Right,
                    future: {
                        leafIds: ["target", "moved"],
                        leafBlockIds: { target: "target", moved: "moved" },
                        movedId: "moved",
                        rects: {
                            target: { top: 0, left: 0, width: 300, height: 400 },
                            moved: { top: 0, left: 300, width: 300, height: 400 },
                        },
                    },
                },
            ];

            const spots = guideSpots(targetRect, "target", optionsWithFuture, layoutPanes);
            expect(spots[0].panes.length).toBe(2);

            const movedPane = spots[0].panes.find((p) => p.moved);
            const targetPane = spots[0].panes.find((p) => !p.moved);

            expect(movedPane).toBeDefined();
            expect(targetPane).toBeDefined();
            expect(movedPane!.left).toBeGreaterThan(targetPane!.left);
        });

        it("handles drop onto itself when target pane is the dragged pane", () => {
            const selfOption: DropOption[] = [
                {
                    direction: DropDirection.Center,
                    join: true,
                    future: {
                        leafIds: ["target"],
                        leafBlockIds: { target: "target" },
                        movedId: "target",
                        rects: {
                            target: targetRect,
                        },
                    },
                },
            ];

            const spots = guideSpots(targetRect, "target", selfOption, layoutPanes);
            expect(spots.length).toBe(1);
            expect(spots[0].direction).toBe(DropDirection.Center);
            expect(spots[0].panes[0].moved).toBe(true);
        });

        it("handles tiny or zero-sized panes gracefully without throwing or NaN", () => {
            const tinyRect: Dimensions = { top: 0, left: 0, width: 0, height: 0 };
            expect(() => guideSpots(tinyRect, "tiny", standardOptions, [{ id: "tiny", rect: tinyRect }])).not.toThrow();
            const spots = guideSpots(tinyRect, "tiny", standardOptions, [{ id: "tiny", rect: tinyRect }]);
            expect(Array.isArray(spots)).toBe(true);
        });
    });

    describe("withWideSpots", () => {
        it("combines own spots with wide spots and removes own spots that overlap with wide spots", () => {
            const ownSpotUnder: GuideSpot = {
                direction: DropDirection.Top,
                x: 500,
                y: 50,
                width: 60,
                height: 40,
                panes: [],
                join: false,
            };

            const ownSpotClear: GuideSpot = {
                direction: DropDirection.Bottom,
                x: 500,
                y: 350,
                width: 60,
                height: 40,
                panes: [],
                join: false,
            };

            const wideSpot: GuideSpot = {
                direction: DropDirection.OuterTop,
                x: 500,
                y: 50, // exact overlap with ownSpotUnder
                width: 70,
                height: 45,
                panes: [],
                join: false,
            };

            const combined = withWideSpots([ownSpotUnder, ownSpotClear], [wideSpot]);

            // wideSpot must be included
            expect(combined).toContain(wideSpot);
            // ownSpotUnder should be pruned due to overlap
            expect(combined).not.toContain(ownSpotUnder);
            // ownSpotClear should be retained
            expect(combined).toContain(ownSpotClear);
        });

        it("memoizes combined spots array when called repeatedly with same spot arrays", () => {
            const own: GuideSpot[] = [];
            const wide: GuideSpot[] = [];

            const first = withWideSpots(own, wide);
            const second = withWideSpots(own, wide);

            expect(first).toBe(second);
        });
    });

    describe("wideZoneAt & wideGuideSpots", () => {
        const layoutPanes = [
            { id: "p1", rect: { top: 0, left: 0, width: 600, height: 800 } },
            { id: "p2", rect: { top: 0, left: 600, width: 600, height: 800 } },
        ];

        it("identifies top, bottom, left, and right wide zones correctly", () => {
            const model = makeMockLayoutModelWithLeafs(layoutPanes);

            // Container: 1200w x 800h. Center is x=600, y=400.
            // Near top center: wide zone top
            expect(wideZoneAt(model, { x: 600, y: 15 })).toBe("top");

            // Near bottom center: wide zone bottom
            expect(wideZoneAt(model, { x: 600, y: 785 })).toBe("bottom");

            // Near left middle: tall zone left
            expect(wideZoneAt(model, { x: 20, y: 400 })).toBe("left");

            // Near right middle: tall zone right
            expect(wideZoneAt(model, { x: 1180, y: 400 })).toBe("right");

            // In the center interior: neither wide nor tall zone
            expect(wideZoneAt(model, { x: 600, y: 400 })).toBeUndefined();
        });

        it("generates side-by-side spots for top and bottom wide zones", () => {
            const options: DropOption[] = [
                { direction: DropDirection.OuterTop },
                { direction: DropDirection.Center },
                { direction: DropDirection.OuterBottom },
            ];

            const spots = wideGuideSpots("top", "target", options, layoutPanes);
            expect(spots.length).toBe(3);

            // Same Y coordinate, spaced out horizontally
            expect(spots[0].y).toBe(spots[1].y);
            expect(spots[1].y).toBe(spots[2].y);
            expect(spots[0].x).toBeLessThan(spots[1].x);
            expect(spots[1].x).toBeLessThan(spots[2].x);
        });

        it("generates vertically stacked spots for left and right tall zones", () => {
            const options: DropOption[] = [
                { direction: DropDirection.OuterLeft },
                { direction: DropDirection.OuterRight },
            ];

            const spots = wideGuideSpots("left", "target", options, layoutPanes);
            expect(spots.length).toBe(2);

            // Same X coordinate, spaced out vertically
            expect(spots[0].x).toBe(spots[1].x);
            expect(spots[0].y).toBeLessThan(spots[1].y);
        });
    });

    describe("spotAt (hit testing)", () => {
        const spot1: GuideSpot = {
            direction: DropDirection.Center,
            x: 200,
            y: 200,
            width: 50,
            height: 50,
            panes: [],
            join: true,
        };

        const spot2: GuideSpot = {
            direction: DropDirection.Right,
            x: 300,
            y: 200,
            width: 50,
            height: 50,
            panes: [],
            join: false,
        };

        it("detects pointer over spot including slop margin", () => {
            // Exactly in the center of spot1
            expect(spotAt([spot1, spot2], { x: 200, y: 200 })).toBe(spot1);

            // Near the boundary within slop
            expect(spotAt([spot1, spot2], { x: 228, y: 200 })).toBe(spot1);

            // In spot2
            expect(spotAt([spot1, spot2], { x: 300, y: 200 })).toBe(spot2);

            // Far outside any spot
            expect(spotAt([spot1, spot2], { x: 50, y: 50 })).toBeUndefined();
        });

        it("resolves the first matching spot when testing borders and corners", () => {
            // Adjacent spots whose slop zones touch at x=228 (spot1 right slop is 230, spot2 left slop is 226)
            const adjacentSpot2 = { ...spot2, x: 256 };
            const hit = spotAt([spot1, adjacentSpot2], { x: 228, y: 200 });
            expect(hit).toBe(spot1);
        });
    });

    describe("activeFor", () => {
        const spots: GuideSpot[] = [
            { direction: DropDirection.Center, x: 0, y: 0, width: 10, height: 10, panes: [], join: true },
            { direction: DropDirection.Top, x: 0, y: 0, width: 10, height: 10, panes: [], join: false },
        ];

        it("returns matching direction when present in spots", () => {
            expect(activeFor(spots, DropDirection.Top)).toBe(DropDirection.Top);
        });

        it("falls back to join spot when direction is undefined or not in spots", () => {
            expect(activeFor(spots, undefined)).toBe(DropDirection.Center);
            expect(activeFor(spots, DropDirection.Bottom)).toBe(DropDirection.Center);
        });
    });

    describe("reactive guide state and lifecycle", () => {
        it("showGuide publishes guide to guideIn and triggers onGuidesShown(true)", () => {
            let shownFlag: boolean | undefined;
            onGuidesShown((s) => (shownFlag = s));

            const model = makeMockLayoutModelWithLeafs([{ id: "p1", rect: { top: 0, left: 0, width: 400, height: 400 } }]);

            createRoot((dispose) => {
                expect(guideIn(model)).toBeUndefined();

                const guide = {
                    targetId: "p1",
                    spots: [],
                    active: DropDirection.Center,
                };

                showGuide(model, guide);

                expect(guideIn(model)).toEqual(guide);
                expect(shownFlag).toBe(true);

                dispose();
            });
        });

        it("markGuideActive updates active direction of current guide", () => {
            const model = makeMockLayoutModelWithLeafs([{ id: "p1", rect: { top: 0, left: 0, width: 400, height: 400 } }]);

            createRoot((dispose) => {
                const spots: GuideSpot[] = [
                    { direction: DropDirection.Center, x: 0, y: 0, width: 10, height: 10, panes: [], join: true },
                    { direction: DropDirection.Top, x: 0, y: 0, width: 10, height: 10, panes: [], join: false },
                ];

                showGuide(model, { targetId: "p1", spots, active: DropDirection.Center });
                expect(guideIn(model)?.active).toBe(DropDirection.Center);

                markGuideActive(model, "p1", DropDirection.Top);
                expect(guideIn(model)?.active).toBe(DropDirection.Top);

                // Mismatching targetId should not mutate active
                markGuideActive(model, "other", DropDirection.Center);
                expect(guideIn(model)?.active).toBe(DropDirection.Top);

                dispose();
            });
        });

        it("hideGuide with grace period delays hiding until GUIDE_GRACE_MS elapses", () => {
            let shownFlag: boolean | undefined;
            onGuidesShown((s) => (shownFlag = s));

            const model = makeMockLayoutModelWithLeafs([{ id: "p1", rect: { top: 0, left: 0, width: 400, height: 400 } }]);

            createRoot((dispose) => {
                showGuide(model, { targetId: "p1", spots: [] });
                expect(guideIn(model)).toBeDefined();

                // Hide with grace period
                hideGuide(model, GUIDE_GRACE_MS);

                // Immediately still shown
                expect(guideIn(model)).toBeDefined();

                // Advance halfway
                vi.advanceTimersByTime(GUIDE_GRACE_MS / 2);
                expect(guideIn(model)).toBeDefined();

                // Advance past grace period
                vi.advanceTimersByTime(GUIDE_GRACE_MS / 2 + 1);
                expect(guideIn(model)).toBeUndefined();
                expect(shownFlag).toBe(false);

                dispose();
            });
        });

        it("hideAllGuides immediately hides guides across all layouts", () => {
            const m1 = makeMockLayoutModelWithLeafs([{ id: "p1", rect: { top: 0, left: 0, width: 400, height: 400 } }]);
            const m2 = makeMockLayoutModelWithLeafs([{ id: "p2", rect: { top: 0, left: 0, width: 400, height: 400 } }]);

            createRoot((dispose) => {
                showGuide(m1, { targetId: "p1", spots: [] });
                showGuide(m2, { targetId: "p2", spots: [] });

                expect(guideIn(m1)).toBeDefined();
                expect(guideIn(m2)).toBeDefined();

                hideAllGuides();

                expect(guideIn(m1)).toBeUndefined();
                expect(guideIn(m2)).toBeUndefined();

                dispose();
            });
        });
    });
});
