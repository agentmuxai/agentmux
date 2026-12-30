// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { setPaneTabMoveGuard } from "@/app/element/pane-tab-move-guard";
import { type MoveHereDeps, moveOpenPaneHere, waitForArrival } from "./move-singleton-here";

/** Where the panes are: `lone` are the blocks alone in a leaf of this tab, `here` every block of this tab's layout. */
function deps(over: Partial<MoveHereDeps> & { lone?: string[]; here?: string[] } = {}): MoveHereDeps & { calls: string[] } {
    const calls: string[] = [];
    const lone = new Set(over.lone ?? ["own-block", "open-block"]);
    const here = new Set(over.here ?? ["own-block", "open-block"]);
    return {
        calls,
        findOpen: async () => "open-block",
        loneNodeId: (blockId) => (lone.has(blockId) ? `node-of-${blockId}` : undefined),
        inThisTab: (blockId) => here.has(blockId),
        swap: (a, b) => calls.push(`swap ${a} ${b}`),
        joinHere: (open, own) => {
            calls.push(`join ${open} into ${own}`);
            return true;
        },
        fromOtherTab: async (open, own) => {
            calls.push(`from-other-tab ${open} into ${own}`);
            return true;
        },
        show: (blockId) => calls.push(`show ${blockId}`),
        ...over,
    };
}

async function run(d: MoveHereDeps & { calls: string[] }) {
    const closeOwn = vi.fn(async () => {
        d.calls.push("close");
    });
    const moved = await moveOpenPaneHere("own-block", "settings", closeOwn, d);
    return { moved, closeOwn };
}

describe("moveOpenPaneHere", () => {
    it("swaps a lone open pane of this tab into this pane's place, closes this pane, then shows the moved one", async () => {
        const d = deps();
        expect((await run(d)).moved).toBe(true);
        expect(d.calls).toEqual(["swap node-of-own-block node-of-open-block", "close", "show open-block"]);
    });

    it("does nothing when no pane of the view is open, or the open one is this pane", async () => {
        for (const found of [null, "own-block"]) {
            const d = deps({ findOpen: async () => found });
            const { moved, closeOwn } = await run(d);
            expect(moved).toBe(false);
            expect(d.calls).toEqual([]);
            expect(closeOwn).not.toHaveBeenCalled();
        }
    });

    it("joins this pane's tabs from a stack of this tab, then closes this pane's own tab", async () => {
        const d = deps({ lone: ["own-block"] });
        expect((await run(d)).moved).toBe(true);
        expect(d.calls).toEqual(["join open-block into own-block", "close", "show open-block"]);
    });

    it("joins this pane's stack when this pane is itself in a stack", async () => {
        const d = deps({ lone: ["open-block"] });
        expect((await run(d)).moved).toBe(true);
        expect(d.calls).toEqual(["join open-block into own-block", "close", "show open-block"]);
    });

    it("takes the pane in from another tab (alone or stacked there), and closes this pane's tab only after it arrived", async () => {
        for (const lone of [[], ["own-block"]]) {
            const d = deps({ lone, here: ["own-block"] });
            expect((await run(d)).moved).toBe(true);
            expect(d.calls).toEqual(["from-other-tab open-block into own-block", "close", "show open-block"]);
        }
    });

    it("leaves everything as it is when the other tab's pane did not arrive", async () => {
        const d = deps({ lone: [], here: ["own-block"], fromOtherTab: async () => false });
        const { moved, closeOwn } = await run(d);
        expect(moved).toBe(false);
        expect(closeOwn).not.toHaveBeenCalled();
        expect(d.calls).toEqual([]);
    });

    it("leaves everything as it is when the layout refuses the join", async () => {
        const d = deps({ lone: [], joinHere: () => false });
        const { moved, closeOwn } = await run(d);
        expect(moved).toBe(false);
        expect(closeOwn).not.toHaveBeenCalled();
    });
});

describe("waitForArrival", () => {
    it("is true at once when the pane is already there, and once it appears while waiting", async () => {
        expect(await waitForArrival(() => true, 100, 10)).toBe(true);
        let polls = 0;
        expect(await waitForArrival(() => ++polls >= 3, 500, 5)).toBe(true);
        expect(polls).toBe(3);
    });

    it("gives up after the wait", async () => {
        expect(await waitForArrival(() => false, 30, 10)).toBe(false);
    });
});

describe("moveOpenPaneHere with typed text that the move would lose", () => {
    afterEach(() => setPaneTabMoveGuard(() => null));

    it.each([
        ["a stack of this tab", { lone: ["own-block"] }],
        ["another window tab", { lone: ["own-block"], here: ["own-block"] }],
    ])("leaves the pane in %s when the person keeps the text", async (_where, over) => {
        setPaneTabMoveGuard(() => Promise.resolve(false));
        const d = deps(over);
        const { moved, closeOwn } = await run(d);
        expect(d.calls).toEqual([]);
        // Not false, on which the tile closes itself and opens the widget, taking the person elsewhere.
        expect(moved).toBe("kept");
        expect(closeOwn).not.toHaveBeenCalled();
    });
});
