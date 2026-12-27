// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, afterEach, describe, expect, it, vi } from "vitest";
import { createRoot, createSignal, createComputed } from "solid-js";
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
    guideSpotsFor,
    wideSpotsFor,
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

        it("marks hovered pane joined in picture() when option is join without future, and none joined otherwise", () => {
            const multiPanes = [
                { id: "p1", rect: { top: 0, left: 0, width: 400, height: 400 } },
                { id: "p2", rect: { top: 0, left: 400, width: 400, height: 400 } },
            ];

            // Join option on p1
            const joinOptions: DropOption[] = [{ direction: DropDirection.Center, join: true }];
            const joinSpots = guideSpots(multiPanes[0].rect, "p1", joinOptions, multiPanes);
            expect(joinSpots[0].panes.length).toBe(2);
            const p1Joined = joinSpots[0].panes.find((p) => p.left === 0);
            const p2Joined = joinSpots[0].panes.find((p) => p.left === 0.5);
            expect(p1Joined?.joined).toBe(true);
            expect(p1Joined?.moved).toBe(false);
            expect(p2Joined?.joined).toBe(false);
            expect(p2Joined?.moved).toBe(false);

            // Non-join option on p1
            const nonJoinOptions: DropOption[] = [{ direction: DropDirection.Top }];
            const nonJoinSpots = guideSpots(multiPanes[0].rect, "p1", nonJoinOptions, multiPanes);
            expect(nonJoinSpots[0].panes.every((p) => !p.joined)).toBe(true);
            expect(nonJoinSpots[0].panes.every((p) => !p.moved)).toBe(true);
        });

        it("calculates exact spot width and height for wide, square, and tall layouts", () => {
            // Wide layout (1200 x 400, ratio 0.5):
            // size = min(1200, 400 / 0.5 = 800) = 800
            // wanted = min(180, max(56, 0.15 * 800 = 120)) = 120
            // fitOf(1200, 3, 1) = 1184 / 3.18 = 372.3
            // fitOf(400, 3, 0.5) = 384 / 1.68 = 228.5
            // fit = 228.5 > 120 => width = 120, height = round(120 * 0.5) = 60
            const wideRect: Dimensions = { top: 0, left: 0, width: 1200, height: 400 };
            const wideSpots = guideSpots(wideRect, "target", standardOptions, [{ id: "target", rect: wideRect }]);
            expect(wideSpots[0].width).toBe(120);
            expect(wideSpots[0].height).toBe(60);

            // Square layout (800 x 800, ratio 1.0):
            // size = 800, wanted = 0.15 * 800 = 120
            // fit = 784 / 3.18 = 246.5 > 120 => width = 120, height = 120
            const squareRect: Dimensions = { top: 0, left: 0, width: 800, height: 800 };
            const squareSpots = guideSpots(squareRect, "target", standardOptions, [{ id: "target", rect: squareRect }]);
            expect(squareSpots[0].width).toBe(120);
            expect(squareSpots[0].height).toBe(120);

            // Tall layout (600 x 900, ratio 1.0):
            // rect.height (900) > rect.width (600) => size = 900
            // wanted = min(180, max(56, 0.15 * 900 = 135)) = 135
            // fitOf(600, 3, 1) = 584 / 3.18 = 183.6 > 135 => width = 135, height = 135
            const tallRect: Dimensions = { top: 0, left: 0, width: 600, height: 900 };
            const tallSpots = guideSpots(tallRect, "target", standardOptions, [{ id: "target", rect: tallRect }]);
            expect(tallSpots[0].width).toBe(135);
            expect(tallSpots[0].height).toBe(135);
        });

        it("hits exact limits: SPOT_W_MAX (180), SPOT_W_BASE (56), and SPOT_W_MIN (28)", () => {
            // SPOT_W_MAX = 180: pane 1500 x 1500
            // size = 1500, wanted = min(180, 0.16 * 1500 = 240) = 180
            // fitOf(1500, 3, 1) = 1484 / 3.16 = 469.6 => width = 180, height = 180
            const maxRect: Dimensions = { top: 0, left: 0, width: 1500, height: 1500 };
            const maxSpots = guideSpots(maxRect, "max", standardOptions, [{ id: "max", rect: maxRect }]);
            expect(maxSpots[0].width).toBe(180);
            expect(maxSpots[0].height).toBe(180);

            // SPOT_W_BASE = 56: pane 300 x 300 in 800 x 800
            // size = 300, 0.16 * 300 = 48 => wanted = max(56, 48) = 56
            // fitOf(300, 3, 1) = 284 / 3.16 = 89.8 > 56 => width = 56, height = 56
            const baseRect: Dimensions = { top: 0, left: 0, width: 300, height: 300 };
            const baseSpots = guideSpots(baseRect, "base", standardOptions, [{ id: "base", rect: { top: 0, left: 0, width: 800, height: 800 } }]);
            expect(baseSpots[0].width).toBe(56);
            expect(baseSpots[0].height).toBe(56);

            // SPOT_W_MIN = 28: pane 100 x 100 in 800 x 800
            // fit = (100 - 16) / 3.16 = 26.58 => width = round(max(28, 26.58)) = 28, height = 28
            const minRect: Dimensions = { top: 0, left: 0, width: 100, height: 100 };
            const minSpots = guideSpots(minRect, "min", standardOptions, [{ id: "min", rect: { top: 0, left: 0, width: 800, height: 800 } }]);
            expect(minSpots[0].width).toBe(28);
            expect(minSpots[0].height).toBe(28);
        });

        it("places outer spots at pane edge when tall enough, beside compass when shorter, and drops them when too small", () => {
            const outerYOptions: DropOption[] = [
                ...standardOptions,
                { direction: DropDirection.OuterTop },
                { direction: DropDirection.OuterBottom },
            ];

            // 1. Tall enough: pane 800 x 800 in 800 x 800
            // width = 120, height = 120, gap = 11, inset = 25
            // edge = 800/2 - 25 - 60 = 315 >= 2*(120+11)+11 = 273 => edge defined (315)
            // OuterTop y = 400 - 315 = 85, OuterBottom y = 400 + 315 = 715
            const tallEnoughRect: Dimensions = { top: 0, left: 0, width: 800, height: 800 };
            const tallEnoughSpots = guideSpots(tallEnoughRect, "t1", outerYOptions, [{ id: "t1", rect: tallEnoughRect }]);
            const outerTop1 = tallEnoughSpots.find((s) => s.direction === DropDirection.OuterTop)!;
            const outerBottom1 = tallEnoughSpots.find((s) => s.direction === DropDirection.OuterBottom)!;
            expect(outerTop1.y).toBe(85);
            expect(outerBottom1.y).toBe(715);

            // 2. Just too short for edge (edgeOf undefined), but fits 5 side by side across height
            // pane 600 x 350 in 600 x 350. ratio = 350/600 = 0.5833...
            // edgeOf(350, ...) is undefined, acrossY becomes 5.
            // outer spots are placed beside compass at 2 * stepY from center
            const shortRect: Dimensions = { top: 0, left: 0, width: 600, height: 350 };
            const shortSpots = guideSpots(shortRect, "t2", outerYOptions, [{ id: "t2", rect: shortRect }]);
            const outerTop2 = shortSpots.find((s) => s.direction === DropDirection.OuterTop)!;
            const outerBottom2 = shortSpots.find((s) => s.direction === DropDirection.OuterBottom)!;
            expect(outerTop2).toBeDefined();
            expect(outerBottom2).toBeDefined();
            const center2 = shortSpots.find((s) => s.direction === DropDirection.Center)!;
            const top2 = shortSpots.find((s) => s.direction === DropDirection.Top)!;
            // Spacing from center to top is stepY; center to outerTop is 2 * stepY
            expect(center2.y - outerTop2.y).toBe(2 * (center2.y - top2.y));
            expect(outerBottom2.y - center2.y).toBe(2 * (shortSpots.find((s) => s.direction === DropDirection.Bottom)!.y - center2.y));
            // Exact width and height: sized(3, 5) with ratio 350/600 = 0.5833 yields width 90, height 53
            expect(outerTop2.width).toBe(90);
            expect(outerTop2.height).toBe(53);
            expect(outerTop2.x).toBe(300);
            expect(outerTop2.y).toBe(53);
            expect(outerBottom2.width).toBe(90);
            expect(outerBottom2.height).toBe(53);
            expect(outerBottom2.x).toBe(300);
            expect(outerBottom2.y).toBe(297);

            // 3. Pane where outer spots stand outside pane (outerY + height / 2 > rect.height / 2)
            // Small height = 120px in 800x800 layout: outer top and bottom omitted
            const tinyHeightRect: Dimensions = { top: 0, left: 0, width: 300, height: 120 };
            const tinyHeightSpots = guideSpots(tinyHeightRect, "t3", outerYOptions, [{ id: "t3", rect: { top: 0, left: 0, width: 800, height: 800 } }]);
            expect(tinyHeightSpots.find((s) => s.direction === DropDirection.OuterTop)).toBeUndefined();
            expect(tinyHeightSpots.find((s) => s.direction === DropDirection.OuterBottom)).toBeUndefined();

            // And small width = 120px with OuterLeft / OuterRight: outer left and right omitted
            const outerXOptions: DropOption[] = [
                ...standardOptions,
                { direction: DropDirection.OuterLeft },
                { direction: DropDirection.OuterRight },
            ];
            const tinyWidthRect: Dimensions = { top: 0, left: 0, width: 120, height: 300 };
            const tinyWidthSpots = guideSpots(tinyWidthRect, "t4", outerXOptions, [{ id: "t4", rect: { top: 0, left: 0, width: 800, height: 800 } }]);
            expect(tinyWidthSpots.find((s) => s.direction === DropDirection.OuterLeft)).toBeUndefined();
            expect(tinyWidthSpots.find((s) => s.direction === DropDirection.OuterRight)).toBeUndefined();
        });

        it("moves compass clear of wide/tall sets: down, up, right, left, beside when short, and staying when nothing fits", () => {
            const layoutPanes = [
                { id: "main", rect: { top: 0, left: 0, width: 1200, height: 800 } },
            ];
            // Bounds: 1200 x 800.
            // wideSize: width=108, height=72, gap=9, inset=13.
            // top set place: { left: 420, right: 780, top: 0, bottom: 94 }.
            // bottom set place: { left: 420, right: 780, top: 706, bottom: 800 }.
            // tallSize: left set place: { left: 0, right: 130, top: 314.5, bottom: 485.5 }.
            // right set place: { left: 1070, right: 1200, top: 314.5, bottom: 485.5 }.

            // 1. Shifts DOWN from top set:
            // Pane at top center: rect { left: 450, top: 0, width: 300, height: 240 }
            // Compass width=56, height=37, gap=5, stepY=42, dy_slop=23.5.
            // Initial center at y = 120. Top spot y = 78. at.top = 78 - 23.5 = 54.5 < 105 (overlaps).
            // Shift dy = 105 - 54.5 = 50.5.
            // Exact landing center y = 120 + 50.5 = 170.5.
            const topRect: Dimensions = { left: 450, top: 0, width: 300, height: 240 };
            const topSpots = guideSpots(topRect, "p-top", standardOptions, layoutPanes);
            const topCenter = topSpots.find((s) => s.direction === DropDirection.Center)!;
            expect(topCenter.x).toBe(600);
            expect(topCenter.y).toBe(170.5);

            // 2. Shifts UP from bottom set:
            // Pane at bottom center: rect { left: 450, top: 560, width: 300, height: 240 }
            // Initial center at y = 680. Bottom spot y = 722. at.bottom = 722 + 23.5 = 745.5 > 695.
            // Shift dy = 695 - 745.5 = -50.5.
            // Exact landing center y = 680 - 50.5 = 629.5.
            const bottomRect: Dimensions = { left: 450, top: 560, width: 300, height: 240 };
            const bottomSpots = guideSpots(bottomRect, "p-bot", standardOptions, layoutPanes);
            const bottomCenter = bottomSpots.find((s) => s.direction === DropDirection.Center)!;
            expect(bottomCenter.x).toBe(600);
            expect(bottomCenter.y).toBe(629.5);

            // 3. Shifts RIGHT from left tall set:
            // Pane at left middle: rect { left: 0, top: 280, width: 360, height: 240 }
            // Initial center at x = 180. Left spot x = 119. at.left = 119 - 33 = 86 < 141.
            // Shift dx = 141 - 86 = 55.
            // Exact landing center x = 180 + 55 = 235.
            const leftRect: Dimensions = { left: 0, top: 280, width: 360, height: 240 };
            const leftSpots = guideSpots(leftRect, "p-left", standardOptions, layoutPanes);
            const leftCenter = leftSpots.find((s) => s.direction === DropDirection.Center)!;
            expect(leftCenter.x).toBe(235);
            expect(leftCenter.y).toBe(400);

            // 4. Shifts LEFT from right tall set:
            // Pane at right middle: rect { left: 840, top: 280, width: 360, height: 240 }
            // Initial center at x = 1020. Right spot x = 1081. at.right = 1081 + 33 = 1114 > 1059.
            // Shift dx = 1059 - 1114 = -55.
            // Exact landing center x = 1020 - 55 = 965.
            const rightRect: Dimensions = { left: 840, top: 280, width: 360, height: 240 };
            const rightSpots = guideSpots(rightRect, "p-right", standardOptions, layoutPanes);
            const rightCenter = rightSpots.find((s) => s.direction === DropDirection.Center)!;
            expect(rightCenter.x).toBe(965);
            expect(rightCenter.y).toBe(400);

            // 5. Beside when short: pane too short to shift down, shifts beside the set:
            // Rect { left: 200, top: 0, width: 800, height: 160 }
            // Moving down requires depth beyond 160, so it shifts beside top set to the left (dx = 420 - 694 = -274)
            // Exact landing center x = 324, y = 80
            const besideRect: Dimensions = { left: 200, top: 0, width: 800, height: 160 };
            const besideSpots = guideSpots(besideRect, "p-beside", standardOptions, layoutPanes);
            const besideCenter = besideSpots.find((s) => s.direction === DropDirection.Center)!;
            expect(besideCenter.x).toBe(324);
            expect(besideCenter.y).toBe(80);

            // 6. Staying when nothing fits: small pane confined inside top set
            // Rect { left: 500, top: 10, width: 200, height: 80 }
            const trappedRect: Dimensions = { left: 500, top: 10, width: 200, height: 80 };
            const trappedSpots = guideSpots(trappedRect, "p-trap", standardOptions, layoutPanes);
            const trappedCenter = trappedSpots.find((s) => s.direction === DropDirection.Center)!;
            expect(trappedCenter.x).toBe(500 + 100);
            expect(trappedCenter.y).toBe(10 + 40);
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

        it("identifies top, bottom, left, and right wide zones with exact boundary tests", () => {
            const model = makeMockLayoutModelWithLeafs(layoutPanes);
            // Container: 1200w x 800h.
            // size: width = 108, height = 72, gap = 10, inset = 23.
            // zoneHeight = 23 + 144 = 167. halfWidth = 2 * 108 + 10 = 226.
            // Top: x in [374, 826], y in [0, 167].
            // Bottom: x in [374, 826], y in [633, 800].
            // tall: zoneWidth = 23 + 216 = 239. halfHeight = 1.5 * 72 + 10 = 118.
            // Left: x in [0, 239], y in [282, 518].
            // Right: x in [961, 1200], y in [282, 518].

            // Top zone edges and 1px outside
            expect(wideZoneAt(model, { x: 600, y: 0 })).toBe("top");
            expect(wideZoneAt(model, { x: 600, y: -1 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 600, y: 167 })).toBe("top");
            expect(wideZoneAt(model, { x: 600, y: 168 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 374, y: 50 })).toBe("top");
            expect(wideZoneAt(model, { x: 373, y: 50 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 826, y: 50 })).toBe("top");
            expect(wideZoneAt(model, { x: 827, y: 50 })).toBeUndefined();

            // Bottom zone edges and 1px outside
            expect(wideZoneAt(model, { x: 600, y: 800 })).toBe("bottom");
            expect(wideZoneAt(model, { x: 600, y: 801 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 600, y: 633 })).toBe("bottom");
            expect(wideZoneAt(model, { x: 600, y: 632 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 374, y: 700 })).toBe("bottom");
            expect(wideZoneAt(model, { x: 373, y: 700 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 826, y: 700 })).toBe("bottom");
            expect(wideZoneAt(model, { x: 827, y: 700 })).toBeUndefined();

            // Left zone edges and 1px outside
            expect(wideZoneAt(model, { x: 0, y: 400 })).toBe("left");
            expect(wideZoneAt(model, { x: -1, y: 400 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 239, y: 400 })).toBe("left");
            expect(wideZoneAt(model, { x: 240, y: 400 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 50, y: 282 })).toBe("left");
            expect(wideZoneAt(model, { x: 50, y: 281 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 50, y: 518 })).toBe("left");
            expect(wideZoneAt(model, { x: 50, y: 519 })).toBeUndefined();

            // Right zone edges and 1px outside
            expect(wideZoneAt(model, { x: 1200, y: 400 })).toBe("right");
            expect(wideZoneAt(model, { x: 1201, y: 400 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 961, y: 400 })).toBe("right");
            expect(wideZoneAt(model, { x: 960, y: 400 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 1150, y: 282 })).toBe("right");
            expect(wideZoneAt(model, { x: 1150, y: 281 })).toBeUndefined();
            expect(wideZoneAt(model, { x: 1150, y: 518 })).toBe("right");
            expect(wideZoneAt(model, { x: 1150, y: 519 })).toBeUndefined();

            // In the center interior: neither wide nor tall zone
            expect(wideZoneAt(model, { x: 600, y: 400 })).toBeUndefined();
        });

        it("returns undefined for wide and tall zones when layout bounds are too small (L344 and L355 guards)", () => {
            // Layout too small for wide guides (100 x 100):
            const tinyModel = makeMockLayoutModelWithLeafs([{ id: "t", rect: { top: 0, left: 0, width: 100, height: 100 } }]);
            expect(wideZoneAt(tinyModel, { x: 50, y: 10 })).toBeUndefined();
            expect(wideGuideSpots("top", "t", [{ direction: DropDirection.Center }], [{ id: "t", rect: { top: 0, left: 0, width: 100, height: 100 } }])).toEqual([]);

            // Layout where tall zones do not fit (200 x 200: 2 * zoneWidth > 0.45 * bounds.width in tallSize at L355):
            const sharedModel = makeMockLayoutModelWithLeafs([{ id: "s", rect: { top: 0, left: 0, width: 200, height: 200 } }]);
            expect(wideZoneAt(sharedModel, { x: 10, y: 100 })).toBeUndefined();
            expect(wideZoneAt(sharedModel, { x: 190, y: 100 })).toBeUndefined();
            expect(wideGuideSpots("left", "s", [{ direction: DropDirection.Center }], [{ id: "s", rect: { top: 0, left: 0, width: 200, height: 200 } }])).toEqual([]);

            // Note on L357 "share ground":
            // In tallSize: if (wide && bounds.height / 2 - halfHeight <= wide.zoneHeight && bounds.width / 2 - wide.halfWidth <= zoneWidth) return undefined;
            // For wide to be defined, L344 requires 2 * zoneHeight <= 0.45 * bounds.height (bounds.height >= 4.44 * zoneHeight).
            // For tall to pass L355, 2 * zoneWidth <= 0.45 * bounds.width.
            // Whenever both L344 and L355 pass, bounds.height / 2 - halfHeight exceeds wide.zoneHeight by at least 29.5px,
            // and bounds.width / 2 - wide.halfWidth exceeds zoneWidth by at least 22.5px.
            // The closest layout (303 x 303) fits both wide and tall zones:
            const closeModel = makeMockLayoutModelWithLeafs([{ id: "c", rect: { top: 0, left: 0, width: 303, height: 303 } }]);
            expect(wideZoneAt(closeModel, { x: 151, y: 5 })).toBe("top");
            expect(wideZoneAt(closeModel, { x: 151, y: 298 })).toBe("bottom");
            expect(wideZoneAt(closeModel, { x: 5, y: 151 })).toBe("left");
            expect(wideZoneAt(closeModel, { x: 298, y: 151 })).toBe("right");
        });

        it("calculates exact width and height for wide guide spots in wide and square layouts", () => {
            const options = [{ direction: DropDirection.Center }];
            // Wide layout (1200 x 400, ratio 0.5):
            // layoutSpot: min(1200, 400 / 0.5 = 800) = 800. width = round(0.09 * 800) = 72, height = 36
            const widePanes = [{ id: "w", rect: { top: 0, left: 0, width: 1200, height: 400 } }];
            const wideSpots = wideGuideSpots("top", "w", options, widePanes);
            expect(wideSpots[0].width).toBe(72);
            expect(wideSpots[0].height).toBe(36);

            // Square layout (800 x 800, ratio 1.0):
            // layoutSpot: min(800, 800) = 800. width = round(0.09 * 800) = 72, height = 72
            const squarePanes = [{ id: "s", rect: { top: 0, left: 0, width: 800, height: 800 } }];
            const squareSpots = wideGuideSpots("top", "s", options, squarePanes);
            expect(squareSpots[0].width).toBe(72);
            expect(squareSpots[0].height).toBe(72);
        });

        it("generates side-by-side spots for top and bottom wide zones with exact coordinates (L398-402)", () => {
            const options: DropOption[] = [
                { direction: DropDirection.OuterTop },
                { direction: DropDirection.Center },
                { direction: DropDirection.OuterBottom },
            ];

            // layoutPanes is 1200 x 800: wideSize has width=108, height=72, gap=10, inset=23.
            // middle = (3-1)/2 = 1. step = width + gap = 118.
            // x coordinates: 600 - 118 = 482, 600, 600 + 118 = 718.
            // top y = inset + height/2 = 23 + 36 = 59.
            // bottom y = bounds.height - inset - height/2 = 800 - 23 - 36 = 741.
            const topSpots = wideGuideSpots("top", "target", options, layoutPanes);
            expect(topSpots.length).toBe(3);
            expect(topSpots[0]).toMatchObject({ x: 482, y: 59, width: 108, height: 72 });
            expect(topSpots[1]).toMatchObject({ x: 600, y: 59, width: 108, height: 72 });
            expect(topSpots[2]).toMatchObject({ x: 718, y: 59, width: 108, height: 72 });

            const bottomSpots = wideGuideSpots("bottom", "target", options, layoutPanes);
            expect(bottomSpots.length).toBe(3);
            expect(bottomSpots[0]).toMatchObject({ x: 482, y: 741, width: 108, height: 72 });
            expect(bottomSpots[1]).toMatchObject({ x: 600, y: 741, width: 108, height: 72 });
            expect(bottomSpots[2]).toMatchObject({ x: 718, y: 741, width: 108, height: 72 });
        });

        it("generates vertically stacked spots for left and right tall zones with exact coordinates (L415-420)", () => {
            const options: DropOption[] = [
                { direction: DropDirection.OuterLeft },
                { direction: DropDirection.OuterRight },
            ];

            // layoutPanes is 1200 x 800: tallSize has width=108, height=72, gap=10, inset=23.
            // middle = (2-1)/2 = 0.5. step = height + gap = 82.
            // y coordinates: 400 - 41 = 359, 400 + 41 = 441.
            // left x = inset + width/2 = 23 + 54 = 77.
            // right x = bounds.width - inset - width/2 = 1200 - 23 - 54 = 1123.
            const leftSpots = wideGuideSpots("left", "target", options, layoutPanes);
            expect(leftSpots.length).toBe(2);
            expect(leftSpots[0]).toMatchObject({ x: 77, y: 359, width: 108, height: 72 });
            expect(leftSpots[1]).toMatchObject({ x: 77, y: 441, width: 108, height: 72 });

            const rightSpots = wideGuideSpots("right", "target", options, layoutPanes);
            expect(rightSpots.length).toBe(2);
            expect(rightSpots[0]).toMatchObject({ x: 1123, y: 359, width: 108, height: 72 });
            expect(rightSpots[1]).toMatchObject({ x: 1123, y: 441, width: 108, height: 72 });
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

        it("detects exact spot boundaries with slop", () => {
            const slop = 5; // for 50px spot, gapOf(50) = Math.max(5, round(50 * 0.09 = 4.5)) = 5
            // Exact right edge: spot1.x + spot1.width/2 + slop = 200 + 25 + 5 = 230
            expect(spotAt([spot1], { x: 230, y: 200 })).toBe(spot1);
            expect(spotAt([spot1], { x: 231, y: 200 })).toBeUndefined();

            // Exact bottom edge: spot1.y + spot1.height/2 + slop = 200 + 25 + 5 = 230
            expect(spotAt([spot1], { x: 200, y: 230 })).toBe(spot1);
            expect(spotAt([spot1], { x: 200, y: 231 })).toBeUndefined();
        });

        it("resolves the first matching spot when testing borders and corners", () => {
            // Adjacent spots whose slop zones touch at x=228 (spot1 right slop is 230, spot2 left slop is 226)
            const adjacentSpot2 = { ...spot2, x: 256 };
            const hit = spotAt([spot1, adjacentSpot2], { x: 228, y: 200 });
            expect(hit).toBe(spot1);
        });
    });

    describe("guideSpotsFor and wideSpotsFor", () => {
        const options: DropOption[] = [{ direction: DropDirection.Center }];
        const rect1 = { top: 0, left: 0, width: 400, height: 400 };
        const rect2 = { top: 0, left: 400, width: 400, height: 400 };
        const model = makeMockLayoutModelWithLeafs([
            { id: "p1", rect: rect1 },
            { id: "p2", rect: rect2 },
        ]);

        it("reuses cached array for same pane and options, but returns new array for different pane", () => {
            const spots1a = guideSpotsFor(model, rect1, "p1", options);
            const spots1b = guideSpotsFor(model, rect1, "p1", options);
            expect(spots1a).toBe(spots1b);

            const spots2 = guideSpotsFor(model, rect2, "p2", options);
            expect(spots2).not.toBe(spots1a);
        });

        it("reuses cached array for same zone and options, but returns new array for different zone or target", () => {
            const wide1a = wideSpotsFor(model, "top", "p1", options);
            const wide1b = wideSpotsFor(model, "top", "p1", options);
            expect(wide1a).toBe(wide1b);

            const wideBottom = wideSpotsFor(model, "bottom", "p1", options);
            expect(wideBottom).not.toBe(wide1a);

            const wideOtherTarget = wideSpotsFor(model, "top", "p2", options);
            expect(wideOtherTarget).not.toBe(wide1a);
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

        it("sameGuide prevents re-running reader when same guide is shown again, but re-runs for different target or active", () => {
            const model = makeMockLayoutModelWithLeafs([{ id: "p1", rect: { top: 0, left: 0, width: 400, height: 400 } }]);

            createRoot((dispose) => {
                let readCount = 0;
                const spots: GuideSpot[] = [];

                createComputed(() => {
                    guideIn(model);
                    readCount++;
                });

                expect(readCount).toBe(1); // initial undefined

                // Show guide
                showGuide(model, { targetId: "p1", spots, active: DropDirection.Center });
                expect(readCount).toBe(2);

                // Show identical guide (same targetId, active, spots) -> sameGuide returns true -> no signal update
                showGuide(model, { targetId: "p1", spots, active: DropDirection.Center });
                expect(readCount).toBe(2);

                // Different active -> re-runs
                showGuide(model, { targetId: "p1", spots, active: DropDirection.Top });
                expect(readCount).toBe(3);

                // Different targetId -> re-runs
                showGuide(model, { targetId: "p2", spots, active: DropDirection.Top });
                expect(readCount).toBe(4);

                // Different spots reference -> re-runs
                showGuide(model, { targetId: "p2", spots: [], active: DropDirection.Top });
                expect(readCount).toBe(5);

                dispose();
            });
        });

        it("showGuide during hideGuide grace period cancels timer and keeps guide displayed", () => {
            let shownFlag: boolean | undefined;
            onGuidesShown((s) => (shownFlag = s));

            const model = makeMockLayoutModelWithLeafs([{ id: "p1", rect: { top: 0, left: 0, width: 400, height: 400 } }]);

            createRoot((dispose) => {
                const guide = { targetId: "p1", spots: [] };
                showGuide(model, guide);
                expect(guideIn(model)).toBeDefined();
                expect(shownFlag).toBe(true);

                // Initiate hide with grace
                hideGuide(model, GUIDE_GRACE_MS);

                // Halfway through grace, a new sample calls showGuide
                vi.advanceTimersByTime(GUIDE_GRACE_MS / 2);
                showGuide(model, guide);

                // Advance past original grace period
                vi.advanceTimersByTime(GUIDE_GRACE_MS);

                // Guide should STILL be shown and onGuidesShown(false) should NOT have fired
                expect(guideIn(model)).toBeDefined();
                expect(shownFlag).toBe(true);

                dispose();
            });
        });

        it("onGuidesShown(false) fires only when the last layout hides its guide (L527)", () => {
            const events: boolean[] = [];
            onGuidesShown((s) => events.push(s));
            const m1 = makeMockLayoutModelWithLeafs([{ id: "p1", rect: { top: 0, left: 0, width: 400, height: 400 } }]);
            const m2 = makeMockLayoutModelWithLeafs([{ id: "p2", rect: { top: 0, left: 0, width: 400, height: 400 } }]);

            createRoot((dispose) => {
                showGuide(m1, { targetId: "p1", spots: [] });
                expect(events).toEqual([true]);

                showGuide(m2, { targetId: "p2", spots: [] });
                // Second layout showing does not fire onGuidesShown(true) again
                expect(events).toEqual([true]);

                // Hide first layout: guided.size is still 1, so onGuidesShown(false) should NOT fire
                hideGuide(m1, 0);
                expect(events).toEqual([true]);

                // Hide second layout: guided.size is now 0, so onGuidesShown(false) fires
                hideGuide(m2, 0);
                expect(events).toEqual([true, false]);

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
