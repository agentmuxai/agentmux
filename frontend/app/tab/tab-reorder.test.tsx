// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The tab bar's end-of-drag cleanup for whole-pane (tile) drags. A stuck
 * `activeDrag` is a dead window tab: its overlay covers the panes and eats
 * every click. Characterises today's behaviour before the safety nets merge
 * (SPEC_DRAG_AND_DROP_CONSOLIDATION_2026_09_27.md §5.1, §5.8).
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({
    endLiveFollow: vi.fn(),
    endedByEscape: vi.fn(async () => false),
    nativeWayland: vi.fn(() => false),
    monitors: [] as any[],
    models: new Map<string, { activeDrag: any }>(),
}));

vi.mock("@atlaskit/pragmatic-drag-and-drop/element/adapter", () => ({
    monitorForElements: (args: any) => {
        hub.monitors.push(args);
        return () => {};
    },
    dropTargetForElements: () => () => {},
}));
vi.mock("@/layout/index", () => ({
    clearCrossTabDrop: () => {},
    getLayoutModelForTabById: (id: string) => hub.models.get(id),
}));
vi.mock("@/layout/lib/crossTabDrag", () => ({ clearCrossTabDrop: () => {} }));
vi.mock("@/layout/lib/layoutIntents", () => ({ layoutDragEnded: () => {} }));
vi.mock("@/app/drag/CrossWindowDragMonitor", () => ({ setCurrentDragPayload: () => {} }));
vi.mock("../store/services", () => ({ WorkspaceService: { ReorderTab: () => Promise.resolve() } }));
vi.mock("@/util/host-caps", () => ({ hostHas: () => true }));
vi.mock("@/app/drag/live-follow", async (importOriginal) => ({
    ...(await importOriginal<Record<string, unknown>>()),
    endLiveFollow: hub.endLiveFollow,
}));
vi.mock("@/app/drag/native-cancel", () => ({ endedByEscape: hub.endedByEscape }));
vi.mock("@/app/host/window-system", async (importOriginal) => ({
    ...(await importOriginal<Record<string, unknown>>()),
    isNativeWayland: hub.nativeWayland,
}));
vi.mock("@/util/platformutil", async (importOriginal) => ({
    ...(await importOriginal<Record<string, unknown>>()),
    isWindows: () => true,
}));

import {
    getCurrentDragPayload,
    isTabHeldInWindow,
    setCurrentDragPayload,
    takeTabBarTearOff,
} from "@/app/drag/drag-payload";
import { beginDrag, endDrag, markReleased, session } from "@/app/drag/drag-session";
import { tabItemType, tileItemType } from "@/app/drag/drag-types";
import { dragActivatedTabIds, startWindowTabDrag } from "./tabbar-dnd";
import { useTabDragAndDrop } from "./tab-reorder";

function fakeModel(id: string) {
    const [get, set] = createSignal(false);
    const model = { id, activeDrag: Object.assign(get, { _set: set }) };
    hub.models.set(id, model);
    return model;
}

/** The tab strip's rect: x 0-500, y 0-30. */
const STRIP_RECT = { left: 0, right: 500, top: 0, bottom: 30, x: 0, y: 0, width: 500, height: 30 };

function mount(stripRect: Record<string, number> = STRIP_RECT) {
    const tabIds = ["tab-1", "tab-2"];
    const models = tabIds.map(fakeModel);
    render(() => {
        let strip!: HTMLDivElement;
        queueMicrotask(() => (strip.getBoundingClientRect = () => stripRect as unknown as DOMRect));
        useTabDragAndDrop(
            { tabBarScrollRef: () => strip },
            () => ({ oid: "ws-1" }) as any,
            () => tabIds,
            vi.fn()
        );
        return <div ref={strip} />;
    });
    return models;
}

/** A pane drag from tab-1 spring-switched through tab-2: its overlay was forced on. */
function springSwitchedThrough(model: { activeDrag: any }, tabId: string) {
    beginDrag("tile", { nodeId: "n1", tabId: "tab-1" });
    model.activeDrag._set(true);
    dragActivatedTabIds.add(tabId);
}

beforeEach(() => {
    hub.monitors = [];
    hub.models.clear();
    dragActivatedTabIds.clear();
});
afterEach(() => {
    cleanup();
    endDrag("cancel");
});

describe("tab bar end-of-drag cleanup (tile drags)", () => {
    it("a window dragend resets every window tab's overlay after a spring switch", () => {
        const [, tab2] = mount();
        springSwitchedThrough(tab2, "tab-2");
        window.dispatchEvent(new Event("dragend"));
        expect(tab2.activeDrag()).toBe(false);
        expect(dragActivatedTabIds.size).toBe(0);
    });

    it("a pointerdown with spring-switched tabs still recorded resets them: the drag ended unobserved", () => {
        const [, tab2] = mount();
        springSwitchedThrough(tab2, "tab-2");
        window.dispatchEvent(new Event("pointerdown"));
        expect(tab2.activeDrag()).toBe(false);
        expect(dragActivatedTabIds.size).toBe(0);
    });

    it("the tile monitor's drop resets the overlays", () => {
        const [tab1, tab2] = mount();
        tab1.activeDrag._set(true);
        springSwitchedThrough(tab2, "tab-2");
        const tileMonitor = hub.monitors.find((m) => m.canMonitor?.({ source: { data: { type: tileItemType } } }));
        expect(tileMonitor).toBeDefined();
        tileMonitor.onDrop({ source: { data: { type: tileItemType } }, location: { current: { dropTargets: [] } } });
        expect(tab1.activeDrag()).toBe(false);
        expect(tab2.activeDrag()).toBe(false);
    });
});

/** A window dragover at (x, y), with a DataTransfer to read the cursor off. */
function dragOverAt(clientX: number, clientY: number) {
    const e = new Event("dragover", { bubbles: true, cancelable: true });
    Object.assign(e, { clientX, clientY });
    Object.defineProperty(e, "dataTransfer", { value: { dropEffect: "none" } });
    document.body.dispatchEvent(e);
    return e as Event & { dataTransfer: { dropEffect: string } };
}

describe("tab bar tear-off cursor (Windows)", () => {
    it("below the strip during a window-tab drag: the plus cursor, since releasing there tears off", async () => {
        mount();
        await Promise.resolve();
        startWindowTabDrag("tab-1", "ws-1", true);
        const e = dragOverAt(200, 200);
        expect(e.defaultPrevented).toBe(true);
        expect(e.dataTransfer.dropEffect).toBe("copy");
    });

    it("over the strip: left to the strip's own drop target", async () => {
        mount();
        await Promise.resolve();
        startWindowTabDrag("tab-1", "ws-1", true);
        const e = dragOverAt(200, 15);
        expect(e.defaultPrevented).toBe(false);
    });

    it("not for other drags, or once the tab's source has released it", async () => {
        mount();
        await Promise.resolve();
        beginDrag("tile", { nodeId: "n1" });
        expect(dragOverAt(200, 200).defaultPrevented).toBe(false);
        startWindowTabDrag("tab-1", "ws-1", true);
        markReleased();
        expect(dragOverAt(200, 200).defaultPrevented).toBe(false);
    });
});

describe("Escape during a window-tab drag", () => {
    const escape = () => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));

    it("marks the drag escaped, for the release to read", () => {
        mount();
        startWindowTabDrag("tab-1", "ws-1", true);
        expect(session()?.escaped).toBeFalsy();
        escape();
        expect(session()?.escaped).toBe(true);
    });

    it("another key does not, and neither does Escape once the tab is released", () => {
        mount();
        startWindowTabDrag("tab-1", "ws-1", true);
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "a" }));
        expect(session()?.escaped).toBeFalsy();
        markReleased();
        escape();
        expect(session()?.escaped).toBeFalsy();
    });

    it("leaves a drag of another kind alone", () => {
        mount();
        beginDrag("tile", { nodeId: "n1", tabId: "tab-1" });
        escape();
        expect(session()?.escaped).toBeFalsy();
    });

    it("stops listening when the tab bar goes", () => {
        mount();
        cleanup();
        startWindowTabDrag("tab-1", "ws-1", true);
        escape();
        expect(session()?.escaped).toBeFalsy();
    });
});

/** The drag's own `dragend`, as the tab bar notes it: its drop effect says a cancel may have happened. */
function dragEndWithEffect(dropEffect: string) {
    const e = new Event("dragend");
    Object.defineProperty(e, "dataTransfer", { value: { dropEffect } });
    window.dispatchEvent(e);
}

describe("a window tab released below the strip", () => {
    it("drops the picture when the drag turns out to have been cancelled", async () => {
        hub.endLiveFollow.mockClear();
        hub.endedByEscape.mockResolvedValueOnce(true);
        mount();
        await Promise.resolve();
        const monitor = hub.monitors.find((m) => m.canMonitor?.({ source: { data: { type: tabItemType } } }));
        startWindowTabDrag("tab-1", "ws-1", true);
        dragEndWithEffect("none");
        await monitor.onDrop({
            source: { data: { type: tabItemType, tabId: "tab-1" } },
            location: { current: { input: { clientX: 200, clientY: 200 }, dropTargets: [] } },
        });
        expect(hub.endLiveFollow).toHaveBeenCalledTimes(1);
    });

    it("takes the release, so the drag monitor keeps the picture for the new window", async () => {
        mount();
        await Promise.resolve();
        const monitor = hub.monitors.find((m) => m.canMonitor?.({ source: { data: { type: tabItemType } } }));
        startWindowTabDrag("tab-1", "ws-1", true);
        await monitor.onDrop({
            source: { data: { type: tabItemType, tabId: "tab-1" } },
            location: { current: { input: { clientX: 200, clientY: 200 }, dropTargets: [] } },
        });
        expect(takeTabBarTearOff()).toBe(true);
    });
});

describe("a window tab released just off the strip", () => {
    /** Releases tab-1 at `at` (by default above the strip but inside the margin), after `ending` has run, and says whether it is held. */
    async function releaseJustOff(ending: () => void, at = { clientX: 200, clientY: -10 }, stripRect?: Record<string, number>) {
        mount(stripRect);
        await Promise.resolve();
        const monitor = hub.monitors.find((m) => m.canMonitor?.({ source: { data: { type: tabItemType } } }));
        window.dispatchEvent(new Event("dragstart"));
        startWindowTabDrag("tab-1", "ws-1", true);
        setCurrentDragPayload({ kind: "tab", tabId: "tab-1", workspaceId: "ws-1" });
        ending();
        await monitor.onDrop({
            source: { data: { type: tabItemType, tabId: "tab-1" } },
            location: { current: { input: at, dropTargets: [] } },
        });
        const payload = getCurrentDragPayload();
        setCurrentDragPayload(null);
        return payload != null && isTabHeldInWindow(payload);
    }

    /** The `drop` of a release over a page that cancelled `dragover`: the monitor hears it before any `dragend`. */
    const dropEvent = () => window.dispatchEvent(new Event("drop"));

    it("is held in the window", async () => {
        expect(await releaseJustOff(() => dragEndWithEffect("move"))).toBe(true);
    });

    it("is held when the release came as a drop", async () => {
        expect(await releaseJustOff(dropEvent)).toBe(true);
    });

    // With no `drop` and no `dragend`, the position is the last one seen over the window, not where the button came up.
    it("is left to the drag monitor when the release reported neither", async () => {
        expect(await releaseJustOff(() => {})).toBe(false);
    });

    // Native Wayland gives no position outside the window: the `dragend` carries the last one seen inside it.
    describe("on native Wayland", () => {
        const strip = { left: 32, right: 510, top: 6, bottom: 33, x: 32, y: 6, width: 478, height: 27 };
        const lastSeen = { clientX: 203, clientY: 4 };

        beforeEach(() => hub.nativeWayland.mockReturnValue(true));
        afterEach(() => hub.nativeWayland.mockReturnValue(false));

        it("a release outside the window is left to the drag monitor", async () => {
            expect(await releaseJustOff(() => dragEndWithEffect("none"), lastSeen, strip)).toBe(false);
        });

        it("a release inside the window, which comes as a drop, is held", async () => {
            expect(await releaseJustOff(dropEvent, lastSeen, strip)).toBe(true);
        });
    });
});
