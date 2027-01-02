// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { dropSplitOfSide, sentDirection, sideOfDirection, splitActionOf } from "./dropSplits";
import { DropDirection, LayoutTreeActionType, type LayoutNode, type LayoutTreeSplitHorizontalAction, type LayoutTreeSplitVerticalAction } from "./types";

describe("dropSplits", () => {
    describe("dropSplitOfSide", () => {
        it("returns inner split definitions for each valid side", () => {
            const up = dropSplitOfSide("up");
            expect(up).toEqual({
                direction: DropDirection.Top,
                side: "up",
                outer: false,
                horizontal: false,
                position: "before",
                sizeFraction: 0.5,
            });

            const right = dropSplitOfSide("right");
            expect(right).toEqual({
                direction: DropDirection.Right,
                side: "right",
                outer: false,
                horizontal: true,
                position: "after",
                sizeFraction: 0.5,
            });

            const down = dropSplitOfSide("down");
            expect(down).toEqual({
                direction: DropDirection.Bottom,
                side: "down",
                outer: false,
                horizontal: false,
                position: "after",
                sizeFraction: 0.5,
            });

            const left = dropSplitOfSide("left");
            expect(left).toEqual({
                direction: DropDirection.Left,
                side: "left",
                outer: false,
                horizontal: true,
                position: "before",
                sizeFraction: 0.5,
            });
        });

        it("returns undefined for undefined or invalid side", () => {
            expect(dropSplitOfSide(undefined)).toBeUndefined();
            expect(dropSplitOfSide("center" as any)).toBeUndefined();
        });
    });

    describe("sideOfDirection", () => {
        it("maps inner and outer drop directions to placement sides", () => {
            expect(sideOfDirection(DropDirection.Top)).toBe("up");
            expect(sideOfDirection(DropDirection.OuterTop)).toBe("up");

            expect(sideOfDirection(DropDirection.Right)).toBe("right");
            expect(sideOfDirection(DropDirection.OuterRight)).toBe("right");

            expect(sideOfDirection(DropDirection.Bottom)).toBe("down");
            expect(sideOfDirection(DropDirection.OuterBottom)).toBe("down");

            expect(sideOfDirection(DropDirection.Left)).toBe("left");
            expect(sideOfDirection(DropDirection.OuterLeft)).toBe("left");
        });

        it("returns undefined for directions without a placement side", () => {
            expect(sideOfDirection(DropDirection.Center)).toBeUndefined();
            expect(sideOfDirection(DropDirection.WideTop)).toBeUndefined();
            expect(sideOfDirection(undefined)).toBeUndefined();
        });
    });

    describe("sentDirection", () => {
        it("preserves inner drop directions", () => {
            expect(sentDirection(DropDirection.Top)).toBe(DropDirection.Top);
            expect(sentDirection(DropDirection.Right)).toBe(DropDirection.Right);
            expect(sentDirection(DropDirection.Bottom)).toBe(DropDirection.Bottom);
            expect(sentDirection(DropDirection.Left)).toBe(DropDirection.Left);
        });

        it("maps outer drop directions to corresponding inner directions", () => {
            expect(sentDirection(DropDirection.OuterTop)).toBe(DropDirection.Top);
            expect(sentDirection(DropDirection.OuterRight)).toBe(DropDirection.Right);
            expect(sentDirection(DropDirection.OuterBottom)).toBe(DropDirection.Bottom);
            expect(sentDirection(DropDirection.OuterLeft)).toBe(DropDirection.Left);
        });

        it("falls back to input direction when no side split exists", () => {
            expect(sentDirection(DropDirection.Center)).toBe(DropDirection.Center);
            expect(sentDirection(DropDirection.WideBottom)).toBe(DropDirection.WideBottom);
            expect(sentDirection(undefined)).toBeUndefined();
        });
    });

    describe("splitActionOf", () => {
        const dummyNode = { id: "node-2" } as LayoutNode;

        it("creates horizontal split action for horizontal splits", () => {
            const split = dropSplitOfSide("right")!;
            const action = splitActionOf(split, "target-1", dummyNode) as LayoutTreeSplitHorizontalAction;

            expect(action.type).toBe(LayoutTreeActionType.SplitHorizontal);
            expect(action.targetNodeId).toBe("target-1");
            expect(action.newNode).toBe(dummyNode);
            expect(action.position).toBe("after");
            expect(action.sizeFraction).toBe(0.5);
            expect("focused" in action).toBe(false);
        });

        it("creates vertical split action for vertical splits", () => {
            const split = dropSplitOfSide("up")!;
            const action = splitActionOf(split, "target-1", undefined) as LayoutTreeSplitVerticalAction;

            expect(action.type).toBe(LayoutTreeActionType.SplitVertical);
            expect(action.targetNodeId).toBe("target-1");
            expect(action.newNode).toBeUndefined();
            expect(action.position).toBe("before");
            expect(action.sizeFraction).toBe(0.5);
            expect("focused" in action).toBe(false);
        });

        it("includes focused flag when explicitly provided", () => {
            const split = dropSplitOfSide("left")!;

            const withFocused = splitActionOf(split, "target-1", dummyNode, true) as LayoutTreeSplitHorizontalAction;
            expect(withFocused.focused).toBe(true);

            const withoutFocused = splitActionOf(split, "target-1", dummyNode, false) as LayoutTreeSplitHorizontalAction;
            expect(withoutFocused.focused).toBe(false);
        });
    });
});
