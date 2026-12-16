// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A floater dragged over this window is shown where it would land by the layout's own landing guides (the ones
 * a tab pill dragged in from another window tab gets), at once, and the drop that is shown is the target the
 * host holds; with no guide under the pointer the host holds none and the floater stays floating.
 */

import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

type HoverPayload = { target_label: string | null; source_label?: string; cursor_x?: number; cursor_y?: number };

const host = vi.hoisted(() => ({
    onHover: null as null | ((p: HoverPayload) => void),
    stored: [] as unknown[][],
    opacity: [] as [string, string, boolean][],
    // What the layout's pill drag is, for the test to set: undefined (no placing), or a drag with the drop it shows.
    pill: undefined as undefined | { armed?: { targetId: string; direction: number } },
    // Whether the layout takes the pointer as a place zone (it is placing after `begin`), or as a join.
    placeZone: true,
    // Whether the layout shows its drop guides (the spots), whatever spot the pointer is on.
    guide: undefined as unknown,
    calls: [] as string[],
}));
vi.mock("@/store/global", () => ({
    getApi: () => ({
        listen: async (_event: string, cb: (p: HoverPayload) => void) => {
            host.onHover = cb;
            return () => {};
        },
        windows: {
            setFloaterFade: async (floater: string, owner: string, faded: boolean) => {
                host.opacity.push([floater, owner, faded]);
            },
            setFloatingRedockTarget: async (...args: unknown[]) => {
                host.stored.push(args);
            },
        },
    }),
}));
vi.mock("@/util/platformutil", () => ({ isWindows: () => false }));

const rect = (left: number, top: number, width: number, height: number) =>
    ({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON() {} }) as DOMRect;
const model = {
    displayContainerRef: { current: null as HTMLElement | null },
    leafs: () => [{ id: "n1", data: { blockId: "b1" } }],
    treeState: { rootNode: {} as object | null },
    getNodeRectById: () => ({ left: 0, top: 0, width: 800, height: 500 }),
};
vi.mock("@/layout/index", () => ({ getLayoutModelForStaticTab: () => model }));
vi.mock("@/layout/lib/pillDragState", () => ({ pillDragIn: () => host.pill }));
vi.mock("@/layout/lib/dropGuides", () => ({ guideIn: () => host.guide }));
vi.mock("@/layout/lib/pillPlacement", () => ({
    beginPillPlacement: (_model: unknown, id: string) => {
        host.calls.push(`begin ${id}`);
        host.pill = host.placeZone ? { armed: { targetId: "n1", direction: 3 } } : undefined;
        return true;
    },
    followPill: () => {
        host.calls.push("follow");
    },
    endPillPlacement: () => {
        host.calls.push("end");
        host.pill = undefined;
    },
}));

import { installFloatingRedockHoverListener } from "./redock-ghost";

/** A hover sample over "main" at (x, y). */
async function hover(x = 100, y = 200, target: string | null = "main") {
    host.onHover!({ target_label: target, source_label: "float-1", cursor_x: x, cursor_y: y });
    await Promise.resolve(); // let fire-and-forget IPCs settle
}

let header: HTMLElement;

beforeAll(async () => {
    installFloatingRedockHoverListener();
    await vi.waitFor(() => expect(host.onHover).not.toBeNull());
});

beforeEach(async () => {
    const container = document.createElement("div");
    container.getBoundingClientRect = () => rect(0, 50, 800, 500);
    const pane = document.createElement("div");
    pane.dataset.blockid = "b1";
    header = document.createElement("div");
    header.dataset.role = "block-header";
    pane.appendChild(header);
    container.appendChild(pane);
    document.body.appendChild(container);
    model.displayContainerRef.current = container;
    model.treeState.rootNode = {};
    // Leave the window so every test starts with nothing shown.
    await hover(0, 0, null);
    host.stored = [];
    host.opacity = [];
    host.calls = [];
    host.pill = undefined;
    host.guide = undefined;
    host.placeZone = true;
});
afterEach(() => {
    document.body.innerHTML = "";
});

describe("redock, shown by the layout's landing guides", () => {
    it("hands the pointer to the layout as a pane from elsewhere on the first sample, and holds the drop it shows", async () => {
        await hover();
        expect(host.calls[0]).toBe("begin floater:float-1");
        expect(host.stored).toEqual([["main", "b1", 3]]);
    });

    it("holds no target where the layout shows no drop: the floater stays floating", async () => {
        await hover();
        host.pill = { armed: undefined };
        await hover(120, 210);
        expect(host.stored.at(-1)).toEqual(["main", null, null]);
    });

    it("follows the pointer in the layout, and holds the target only once", async () => {
        await hover();
        await hover(120, 210);
        expect(host.calls.at(-1)).toBe("follow");
        expect(host.stored).toEqual([["main", "b1", 3]]);
    });

    it("joins the pane's tabs over its header, where the layout places nothing: the header flashes and the target is the pane's middle", async () => {
        host.placeZone = false;
        header.getBoundingClientRect = () => rect(0, 190, 800, 30); // the pointer (100, 200) is on the header
        await hover();
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(true);
        expect(host.stored.at(-1)).toEqual(["main", "b1", 8]);
    });

    it("over a body, off the guides and off the header: no flash, no target, the floater stays floating", async () => {
        host.placeZone = false;
        header.getBoundingClientRect = () => rect(0, 50, 800, 30); // the header is elsewhere: the pointer is over the body
        await hover();
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
        expect(host.stored.at(-1)).toBeUndefined();
    });

    it("takes the flash's budget treatment off the header with the flash", async () => {
        host.placeZone = false;
        header.getBoundingClientRect = () => rect(0, 190, 800, 30);
        await hover();
        header.classList.add("pane-header--no-blink", "pane-header--no-invert"); // as a spent budget leaves it
        await hover(100, 200, null);
        expect(header.className).toBe("");
    });

    it("takes the join flash off when the pointer goes to a place zone", async () => {
        host.placeZone = false;
        header.getBoundingClientRect = () => rect(0, 190, 800, 30);
        await hover();
        host.placeZone = true;
        await hover(120, 210);
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
        expect(host.stored.at(-1)).toEqual(["main", "b1", 3]);
    });

    it("makes the floater see-through over a guide, and opaque again off it", async () => {
        await hover();
        expect(host.opacity).toEqual([["float-1", "main", true]]);
        await hover(120, 210); // still over the guide: nothing more is sent
        expect(host.opacity).toEqual([["float-1", "main", true]]);
        host.pill = { armed: undefined }; // off every guide, over a body
        await hover(140, 220);
        expect(host.opacity).toEqual([["float-1", "main", true], ["float-1", "main", false]]);
    });

    it("makes the floater see-through while the guides are up and the pointer is off every spot, and opaque when they go", async () => {
        await hover(); // over a spot
        host.pill = { armed: undefined }; // off the spots, over the body
        host.guide = { targetId: "n1" }; // but the guides are still shown, for the pointer to find a spot
        await hover(140, 220);
        expect(host.stored.at(-1)).toEqual(["main", null, null]); // no drop is held
        expect(host.opacity).toEqual([["float-1", "main", true]]); // and the floater stays see-through: no change was sent
        host.guide = undefined; // the guides are down
        await hover(160, 230);
        expect(host.opacity.at(-1)).toEqual(["float-1", "main", false]);
    });

    it("makes the floater see-through when the guides come up before any spot is under the pointer", async () => {
        host.placeZone = false;
        await hover(); // not a place zone yet: nothing shown
        host.placeZone = true;
        host.pill = { armed: undefined };
        host.guide = { targetId: "n1" };
        await hover(130, 215);
        expect(host.opacity).toEqual([["float-1", "main", true]]);
    });

    it("makes the floater see-through over a header, so the flash shows, and opaque when it leaves", async () => {
        host.placeZone = false;
        header.getBoundingClientRect = () => rect(0, 190, 800, 30);
        await hover();
        expect(host.opacity).toEqual([["float-1", "main", true]]);
        await hover(100, 200, null);
        expect(host.opacity.at(-1)).toEqual(["float-1", "main", false]);
    });

    it("leaves the floater opaque over a body off the guides and the header", async () => {
        host.placeZone = false;
        header.getBoundingClientRect = () => rect(0, 50, 800, 30);
        await hover();
        expect(host.opacity).toEqual([]);
    });

    it("docks into a window with no pane whole", async () => {
        model.treeState.rootNode = null;
        await hover();
        await hover(120, 210); // every sample: the target is held once, never cleared and set again
        expect(host.calls).toEqual([]);
        expect(host.stored).toEqual([["main", "", 8]]);
    });

    it("takes the drop down, and forgets the target, when the floater leaves this window", async () => {
        await hover();
        await hover(100, 200, "window-2");
        expect(host.calls.at(-1)).toBe("end");
        expect(host.stored.at(-1)).toEqual(["main", null, null]);
    });

    it("drops nothing over the tab bar, outside the layout", async () => {
        await hover(100, 20);
        expect(host.calls).toEqual([]);
        expect(host.stored).toEqual([]);
    });

    it("sends no clear while nothing was shown: nothing was stored", async () => {
        await hover(100, 20);
        await hover(100, 200, null);
        expect(host.stored).toEqual([]);
    });
});
