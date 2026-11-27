// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A floater dragged over this window is shown where it would land by the layout's own landing guides (the ones
 * a tab pill dragged in from another window tab gets), once the dwell arms the drop, and the drop that is
 * shown is the target the host holds. SPEC_FLOATING_PANE_REDOCK_DWELL_2026_09_09.md §10.
 */

import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { REDOCK_DWELL_MS } from "./floating-pane-constants";

type HoverPayload = { target_label: string | null; source_label?: string; cursor_x?: number; cursor_y?: number };

const host = vi.hoisted(() => ({
    onHover: null as null | ((p: HoverPayload) => void),
    stored: [] as unknown[][],
    // What the layout's pill drag is, for the test to set: undefined (no placing), or a drag with the drop it shows.
    pill: undefined as undefined | { armed?: { targetId: string; direction: number } },
    // Whether the layout takes the pointer as a place zone (it is placing after `begin`), or as a join.
    placeZone: true,
    calls: [] as string[],
}));
vi.mock("@/store/global", () => ({
    getApi: () => ({
        listen: async (_event: string, cb: (p: HoverPayload) => void) => {
            host.onHover = cb;
            return () => {};
        },
        windows: {
            setFloatingRedockTarget: async (...args: unknown[]) => {
                host.stored.push(args);
            },
        },
    }),
}));
vi.mock("@/util/platformutil", () => ({ isWindows: () => false }));

const rect = (left: number, top: number, width: number, height: number) => ({ left, top, width, height, right: left + width, bottom: top + height, x: left, y: top, toJSON() {} }) as DOMRect;
const model = {
    displayContainerRef: { current: null as HTMLElement | null },
    leafs: () => [{ id: "n1", data: { blockId: "b1" } }],
    getNodeRectById: () => ({ left: 0, top: 0, width: 800, height: 500 }),
};
vi.mock("@/layout/index", () => ({ getLayoutModelForStaticTab: () => model }));
vi.mock("@/layout/lib/pillDragState", () => ({ pillDragIn: () => host.pill }));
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

let now = 0;

/** A hover sample over "main" at (x, y), `dt` ms after the previous one. */
async function hover(dt: number, x = 100, y = 200, target: string | null = "main") {
    now += dt;
    host.onHover!({ target_label: target, source_label: "float-1", cursor_x: x, cursor_y: y });
    await Promise.resolve(); // let fire-and-forget IPCs settle
}

/** Dwell over the window until the drop is armed. */
async function arm() {
    await hover(10);
    await hover(100);
    await hover(REDOCK_DWELL_MS);
}

let header: HTMLElement;

beforeAll(async () => {
    vi.spyOn(performance, "now").mockImplementation(() => now);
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
    // Leave the window so every test starts disarmed.
    await hover(1000, 0, 0, null);
    host.stored = [];
    host.calls = [];
    host.pill = undefined;
    host.placeZone = true;
});
afterEach(() => {
    document.body.innerHTML = "";
});

describe("redock, shown by the layout's landing guides", () => {
    it("shows nothing, and holds no target, until the dwell arms the drop", async () => {
        await hover(10);
        expect(host.calls).toEqual([]);
        expect(host.stored).toEqual([]);
    });

    it("hands the pointer to the layout as a pane from elsewhere once armed, and holds the drop it shows", async () => {
        await arm();
        expect(host.calls[0]).toBe("begin floater:float-1");
        expect(host.stored).toEqual([["main", "b1", 3]]);
    });

    it("follows the pointer in the layout, and holds the target only once", async () => {
        await arm();
        await hover(100, 110, 205);
        expect(host.calls.at(-1)).toBe("follow");
        expect(host.stored).toEqual([["main", "b1", 3]]);
    });

    it("joins the pane's tabs where the layout places nothing: its header flashes and the target is its middle", async () => {
        host.placeZone = false;
        await arm();
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(true);
        expect(host.stored.at(-1)).toEqual(["main", "b1", 8]);
    });

    it("takes the join flash off when the pointer goes to a place zone", async () => {
        host.placeZone = false;
        await arm();
        host.placeZone = true;
        await hover(100, 110, 205);
        expect(header.classList.contains("pane-header--foreign-hover")).toBe(false);
        expect(host.stored.at(-1)).toEqual(["main", "b1", 3]);
    });

    it("takes the drop down, and forgets the target, when the cursor speeds off", async () => {
        await arm();
        await hover(10, 900, 200); // 800 px in 10 ms
        expect(host.calls.at(-1)).toBe("end");
        expect(host.stored.at(-1)).toEqual(["main", null, null]);
    });

    it("takes the drop down, and forgets the target, when the floater leaves this window", async () => {
        await arm();
        await hover(10, 100, 200, "window-2");
        expect(host.calls.at(-1)).toBe("end");
        expect(host.stored.at(-1)).toEqual(["main", null, null]);
    });

    it("drops nothing over the tab bar, outside the layout", async () => {
        await hover(10, 100, 20);
        await hover(100, 100, 20);
        await hover(REDOCK_DWELL_MS, 100, 20);
        expect(host.calls).toEqual([]);
        expect(host.stored).toEqual([]);
    });

    it("sends no clear while nothing was shown: nothing was stored", async () => {
        await hover(10);
        await hover(10, 100, 200, null);
        expect(host.stored).toEqual([]);
    });
});
