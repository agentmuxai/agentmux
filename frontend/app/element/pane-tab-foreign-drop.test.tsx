// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, render } from "@solidjs/testing-library";
import {
    foreignDropHighlightFor,
    foreignDropRootFor,
    incomingTabLabel,
    useForeignTabDrop,
    type PaneTabBodyDrop,
} from "./pane-tab-foreign-drop";
import { paneTabItemType } from "@/app/drag/drag-types";
import * as landingModule from "./pane-tab-landing";

const dropTargetCalls: any[] = [];
const payloadCalls: unknown[] = [];
const currentPayload: { val: any } = { val: null };
const tearOffCalls = { hold: 0, offered: false, shown: 0 };
const pillPlacementCalls = {
    begun: [] as any[],
    registered: [] as any[],
    followed: [] as any[],
    dropped: [] as any[],
    zone: { kind: "none" } as any,
    zoneReads: 0,
    takes: false,
    placing: false,
    drops: true,
};
const ghostCalls: any[] = [];
const clearGhostCalls: number[] = [];

vi.mock("@atlaskit/pragmatic-drag-and-drop/element/adapter", () => ({
    dropTargetForElements: (config: any) => {
        dropTargetCalls.push(config);
        return () => {
            const idx = dropTargetCalls.indexOf(config);
            if (idx >= 0) dropTargetCalls.splice(idx, 1);
        };
    },
}));

vi.mock("@/app/drag/CrossWindowDragMonitor", () => ({
    getCurrentDragPayload: () => currentPayload.val,
    setCurrentDragPayload: (p: unknown) => {
        currentPayload.val = p;
        payloadCalls.push(p);
    },
}));

vi.mock("@/layout/lib/tabTearOff", () => ({
    holdTabTearOff: () => { tearOffCalls.hold++; },
    tabTearOffOffered: () => tearOffCalls.offered,
    tabTearOffShown: () => { tearOffCalls.shown++; },
}));

vi.mock("@/layout/lib/paneBodyDrop", () => ({
    showPillGhost: (...args: any[]) => ghostCalls.push(args),
    clearPillGhost: () => clearGhostCalls.push(1),
}));

vi.mock("@/layout/lib/pillDragState", () => ({
    pillPlacingIn: () => pillPlacementCalls.placing,
}));

vi.mock("@/layout/lib/pillPlacement", () => ({
    beginPillPlacement: (...args: any[]) => {
        pillPlacementCalls.begun.push(args);
        return pillPlacementCalls.takes;
    },
    panePillZone: () => {
        pillPlacementCalls.zoneReads++;
        return pillPlacementCalls.zone;
    },
    followPill: (...args: any[]) => { pillPlacementCalls.followed.push(args); },
    dropPill: (...args: any[]) => {
        pillPlacementCalls.dropped.push(args);
        return pillPlacementCalls.drops;
    },
    registerPillPane: (...args: any[]) => {
        pillPlacementCalls.registered.push(args);
        return () => {
            const idx = pillPlacementCalls.registered.indexOf(args);
            if (idx >= 0) pillPlacementCalls.registered.splice(idx, 1);
        };
    },
}));

describe("incomingTabLabel", () => {
    it("returns null when drag item is not a pane tab", () => {
        expect(incomingTabLabel({ type: "file", blockId: "b1" }, new Set())).toBeNull();
        expect(incomingTabLabel({ type: undefined }, new Set())).toBeNull();
    });

    it("handles multi-tab drags based on what is missing from here", () => {
        const here = new Set(["t1", "t2"]);
        // Multi-tab: blockIds contains ["t1", "t2"] -> every tab already here -> null
        expect(
            incomingTabLabel(
                { type: paneTabItemType, blockId: "t1", blockIds: ["t1", "t2"] },
                here,
            ),
        ).toBeNull();

        // 1 tab added
        expect(
            incomingTabLabel(
                { type: paneTabItemType, blockId: "t1", blockIds: ["t1", "t3"] },
                here,
            ),
        ).toBe("1 tab");

        // Several tabs added
        expect(
            incomingTabLabel(
                { type: paneTabItemType, blockId: "t1", blockIds: ["t1", "t3", "t4", "t5"] },
                here,
            ),
        ).toBe("3 tabs");
    });

    it("handles single-tab drags: returns title, fallback Tab, or null if already here or invalid", () => {
        const here = new Set(["t1"]);

        // Non-string blockId -> null
        expect(incomingTabLabel({ type: paneTabItemType, blockId: 123 }, here)).toBeNull();

        // Already here -> null
        expect(incomingTabLabel({ type: paneTabItemType, blockId: "t1", label: "My Tab" }, here)).toBeNull();

        // Foreign tab with label -> label
        expect(incomingTabLabel({ type: paneTabItemType, blockId: "t2", label: "Terminal" }, here)).toBe("Terminal");

        // Foreign tab without label or empty label -> fallback "Tab"
        expect(incomingTabLabel({ type: paneTabItemType, blockId: "t2", label: "" }, here)).toBe("Tab");
        expect(incomingTabLabel({ type: paneTabItemType, blockId: "t2" }, here)).toBe("Tab");
    });
});

describe("foreignDropRootFor and foreignDropHighlightFor", () => {
    let container: HTMLDivElement;

    beforeEach(() => {
        container = document.createElement("div");
        document.body.appendChild(container);
    });

    afterEach(() => {
        container.remove();
    });

    it("resolves to enclosing pane when strip is in a block-header inside a pane", () => {
        container.innerHTML = `
            <div data-role="pane" id="pane-el">
                <div data-role="block-header" id="header-el">
                    <div id="strip-el"></div>
                </div>
                <div id="body-el"></div>
            </div>
        `;
        const strip = container.querySelector("#strip-el") as HTMLElement;
        const header = container.querySelector("#header-el") as HTMLElement;
        const pane = container.querySelector("#pane-el") as HTMLElement;

        expect(foreignDropRootFor(strip)).toBe(pane);
        expect(foreignDropHighlightFor(strip)).toBe(header);
    });

    it("resolves to header when strip is in a block-header without enclosing pane", () => {
        container.innerHTML = `
            <div data-role="block-header" id="header-el">
                <div id="strip-el"></div>
            </div>
        `;
        const strip = container.querySelector("#strip-el") as HTMLElement;
        const header = container.querySelector("#header-el") as HTMLElement;

        expect(foreignDropRootFor(strip)).toBe(header);
        expect(foreignDropHighlightFor(strip)).toBe(header);
    });

    it("resolves to strip itself when strip is not hosted in a block-header", () => {
        container.innerHTML = `<div id="strip-el"></div>`;
        const strip = container.querySelector("#strip-el") as HTMLElement;

        expect(foreignDropRootFor(strip)).toBe(strip);
        expect(foreignDropHighlightFor(strip)).toBe(strip);
    });
});

function TestHarness(props: any) {
    let stripEl: HTMLDivElement | undefined;
    const state = useForeignTabDrop(props, () => stripEl);
    props.onReady?.(state);

    if (props.noHeader) {
        return <div ref={(el) => (stripEl = el)} id="strip-el">Strip</div>;
    }

    return (
        <div data-role="pane" ref={(el) => props.onPaneEl?.(el)}>
            <div data-role="block-header" ref={(el) => props.onHeaderEl?.(el)}>
                <div ref={(el) => (stripEl = el)} id="strip-el">Strip</div>
            </div>
        </div>
    );
}

describe("useForeignTabDrop", () => {
    let markLandedSpy: ReturnType<typeof vi.spyOn>;

    beforeEach(() => {
        dropTargetCalls.length = 0;
        payloadCalls.length = 0;
        currentPayload.val = null;
        tearOffCalls.hold = 0;
        tearOffCalls.offered = false;
        tearOffCalls.shown = 0;
        ghostCalls.length = 0;
        clearGhostCalls.length = 0;
        pillPlacementCalls.begun = [];
        pillPlacementCalls.registered = [];
        pillPlacementCalls.followed = [];
        pillPlacementCalls.dropped = [];
        pillPlacementCalls.zone = { kind: "none" };
        pillPlacementCalls.zoneReads = 0;
        pillPlacementCalls.takes = false;
        pillPlacementCalls.placing = false;
        pillPlacementCalls.drops = true;
        vi.useFakeTimers();
        markLandedSpy = vi.spyOn(landingModule, "markLanded");
    });

    afterEach(() => {
        cleanup();
        vi.useRealTimers();
        markLandedSpy.mockRestore();
    });

    it("returns early without registering dropTarget when stripEl, onReceiveForeignTab or paneKey is missing", () => {
        // Missing onReceiveForeignTab
        render(() => <TestHarness tabs={[]} getId={(t: any) => t.id} paneKey="p1" />);
        expect(dropTargetCalls).toHaveLength(0);

        // Missing paneKey
        render(() => <TestHarness tabs={[]} getId={(t: any) => t.id} onReceiveForeignTab={vi.fn()} />);
        expect(dropTargetCalls).toHaveLength(0);
    });

    it("toggles highlightStrip and applies hover classes to header element based on flash budget", async () => {
        let mockTime = 1000;
        const perfSpy = vi.spyOn(performance, "now").mockImplementation(() => mockTime);

        let state: any;
        let headerEl: HTMLElement | undefined;

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                onReady={(s: any) => { state = s; }}
                onHeaderEl={(el: any) => { headerEl = el; }}
            />
        ));

        // Area > EXEMPT_AREA_PX2 (10,912 px²) so budget applies
        headerEl!.getBoundingClientRect = () => ({
            left: 0, top: 0, right: 400, bottom: 50, width: 400, height: 50, x: 0, y: 0, toJSON: () => {},
        });

        // Since highlightEl (headerEl) !== stripEl, highlightStrip flips to false
        expect(state.highlightStrip()).toBe(false);
        expect(dropTargetCalls).toHaveLength(1);

        const registration = dropTargetCalls[0];

        // 1st entry: budget allows "blink"
        mockTime = 1000;
        registration.onDragEnter({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2", label: "Foreign" } },
            location: { current: { input: { clientX: 10, clientY: 10 } } },
        });

        await Promise.resolve();
        expect(state.foreignHover()).toBe(true);
        expect(state.flash()).toBe("blink");
        expect(headerEl!.classList.contains("pane-header--foreign-hover")).toBe(true);
        expect(headerEl!.classList.contains("pane-header--no-blink")).toBe(false);

        mockTime = 1050;
        registration.onDragLeave();
        await Promise.resolve();

        // 2nd entry immediately: all 6 changes consumed, budget depleted to "plain"
        mockTime = 1060;
        registration.onDragEnter({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2", label: "Foreign" } },
            location: { current: { input: { clientX: 10, clientY: 10 } } },
        });
        await Promise.resolve();
        expect(state.flash()).toBe("plain");
        expect(headerEl!.classList.contains("pane-header--no-invert")).toBe(true);

        mockTime = 1070;
        registration.onDragLeave();
        await Promise.resolve();

        // Advance time by 1150ms (mockTime = 2200): earlier changes expire, leaving budget for "steady"
        mockTime = 2200;
        registration.onDragEnter({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2", label: "Foreign" } },
            location: { current: { input: { clientX: 10, clientY: 10 } } },
        });
        await Promise.resolve();
        expect(state.flash()).toBe("steady");
        expect(headerEl!.classList.contains("pane-header--no-blink")).toBe(true);

        // Drag leave clears hover classes
        registration.onDragLeave();
        await Promise.resolve();
        expect(state.foreignHover()).toBe(false);
        expect(headerEl!.classList.contains("pane-header--foreign-hover")).toBe(false);
        expect(headerEl!.classList.contains("pane-header--no-blink")).toBe(false);
        expect(headerEl!.classList.contains("pane-header--no-invert")).toBe(false);

        perfSpy.mockRestore();
    });

    it("keeps highlightStrip true when strip is not in a header", () => {
        let state: any;
        render(() => (
            <TestHarness
                noHeader
                tabs={[{ id: "t1" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                onReady={(s: any) => { state = s; }}
            />
        ));
        expect(state.highlightStrip()).toBe(true);
    });

    it("canDropForeign: checks item type, multi-tabs delegation, and single tab source pane rules", () => {
        const acceptsForeignTabs = vi.fn((ids: readonly string[]) => ids.includes("t3"));
        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                acceptsForeignTabs={acceptsForeignTabs}
            />
        ));

        const reg = dropTargetCalls[0];

        // 1. Wrong type returns false
        expect(reg.canDrop({ source: { data: { type: "other" } } })).toBe(false);

        // 2. Multi-tab delegates to acceptsForeignTabs
        expect(
            reg.canDrop({ source: { data: { type: paneTabItemType, blockId: "t1", blockIds: ["t1", "t3"] } } }),
        ).toBe(true);
        expect(acceptsForeignTabs).toHaveBeenCalledWith(["t1", "t3"]);
        expect(
            reg.canDrop({ source: { data: { type: paneTabItemType, blockId: "t1", blockIds: ["t1", "t2"] } } }),
        ).toBe(false);

        // 3. Single tab from another pane returns true
        expect(
            reg.canDrop({ source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } } }),
        ).toBe(true);

        // 4. Single tab from same pane without bodyDrop returns false
        expect(
            reg.canDrop({ source: { data: { type: paneTabItemType, blockId: "t1", sourceNodeId: "pane-1" } } }),
        ).toBe(false);
    });

    it("canDropForeign with bodyDrop: allows same-pane tab only when at least 2 tabs stay behind", () => {
        const bodyDrop: PaneTabBodyDrop = {
            model: { showOverlay: { _set: vi.fn() } } as any,
            hasBody: () => true,
            place: vi.fn(),
        };

        // Case A: 1 tab only -> cannot place from same pane
        const { unmount } = render(() => (
            <TestHarness
                tabs={[{ id: "t1" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                bodyDrop={bodyDrop}
            />
        ));
        const regSingle = dropTargetCalls[0];
        expect(
            regSingle.canDrop({ source: { data: { type: paneTabItemType, blockId: "t1", sourceNodeId: "pane-1" } } }),
        ).toBe(false);
        unmount();

        // Case B: 2 tabs -> can place from same pane
        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }, { id: "t2" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                bodyDrop={bodyDrop}
            />
        ));
        const regTwo = dropTargetCalls[0];
        expect(
            regTwo.canDrop({ source: { data: { type: paneTabItemType, blockId: "t1", sourceNodeId: "pane-1" } } }),
        ).toBe(true);
    });

    it("dropForeign: drops single tab, honors keepSeparate on Alt, and marks landing on success", () => {
        const onReceiveForeignTab = vi.fn().mockReturnValue(true);

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={onReceiveForeignTab}
            />
        ));
        const reg = dropTargetCalls[0];

        // Plain drop without Alt
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 0, clientY: 0, altKey: false } } },
        });

        expect(onReceiveForeignTab).not.toHaveBeenCalled();
        vi.runAllTimers();
        expect(onReceiveForeignTab).toHaveBeenCalledWith("t2");
        expect(markLandedSpy).toHaveBeenCalledWith("t2", "pane-1");

        // Drop with Alt held: passes { keepSeparate: true }
        markLandedSpy.mockClear();
        onReceiveForeignTab.mockClear();
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t3", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 0, clientY: 0, altKey: true } } },
        });
        vi.runAllTimers();
        expect(onReceiveForeignTab).toHaveBeenCalledWith("t3", { keepSeparate: true });
        expect(markLandedSpy).toHaveBeenCalledWith("t3", "pane-1");

        // Refused drop returning false: does NOT mark landed
        markLandedSpy.mockClear();
        onReceiveForeignTab.mockReturnValue(false);
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t4", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 0, clientY: 0, altKey: false } } },
        });
        vi.runAllTimers();
        expect(onReceiveForeignTab).toHaveBeenCalledWith("t4");
        expect(markLandedSpy).not.toHaveBeenCalled();
    });

    it("dropForeign: drops multi tabs over header, honors keepSeparate, and ignores drops over body", () => {
        let headerEl: HTMLElement | undefined;
        const onReceiveForeignTabs = vi.fn().mockReturnValue(["t2", "t3"]);
        const bodyDrop: PaneTabBodyDrop = {
            model: { showOverlay: { _set: vi.fn() } } as any,
            hasBody: () => true,
            place: vi.fn(),
        };

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                onReceiveForeignTabs={onReceiveForeignTabs}
                bodyDrop={bodyDrop}
                onHeaderEl={(el: any) => { headerEl = el; }}
            />
        ));

        headerEl!.getBoundingClientRect = () => ({
            left: 0, top: 0, right: 200, bottom: 40, width: 200, height: 40, x: 0, y: 0, toJSON: () => {},
        });

        const reg = dropTargetCalls[0];

        // 1. Multi-tab drop released over BODY (pointer y = 100 > header bottom 40): does NOT dock
        currentPayload.val = { kind: "pane-tab", blockId: "t2" };
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t2", blockIds: ["t2", "t3"], sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 50, clientY: 100 } } },
        });
        vi.runAllTimers();
        expect(onReceiveForeignTabs).not.toHaveBeenCalled();
        expect(markLandedSpy).not.toHaveBeenCalled();
        // Clears drag payload when source was foreign pane
        expect(currentPayload.val).toBeNull();

        // Same-pane multi-tab drop over body does NOT clear drag payload
        currentPayload.val = { kind: "pane-tab", blockId: "t2" };
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t2", blockIds: ["t2", "t3"], sourceNodeId: "pane-1" } },
            location: { current: { input: { clientX: 50, clientY: 100 } } },
        });
        vi.runAllTimers();
        expect(currentPayload.val).not.toBeNull();

        // 2. Multi-tab drop over HEADER (pointer y = 20 <= header bottom 40): docks
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t2", blockIds: ["t2", "t3"], sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 50, clientY: 20, altKey: true } } },
        });
        vi.runAllTimers();
        expect(onReceiveForeignTabs).toHaveBeenCalledWith(["t2", "t3"], "t2", { keepSeparate: true });
        expect(markLandedSpy).toHaveBeenCalledWith(["t2", "t3"], "pane-1");

        // 3. Multi-tab drop where onReceiveForeignTabs returns false: does NOT mark landed
        markLandedSpy.mockClear();
        onReceiveForeignTabs.mockReturnValue(false);
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t2", blockIds: ["t2", "t3"], sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 50, clientY: 20, altKey: false } } },
        });
        vi.runAllTimers();
        expect(markLandedSpy).not.toHaveBeenCalled();

        // 4. Multi-tab drop on header-only pane (hasBody: false) docks anywhere
        bodyDrop.hasBody = () => false;
        markLandedSpy.mockClear();
        onReceiveForeignTabs.mockReturnValue(["t2", "t3"]);
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t2", blockIds: ["t2", "t3"], sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 50, clientY: 100 } } },
        });
        vi.runAllTimers();
        expect(onReceiveForeignTabs).toHaveBeenCalled();
        expect(markLandedSpy).toHaveBeenCalledWith(["t2", "t3"], "pane-1");
    });

    it("dropForeign with bodyDrop: places pill on body when zone is place, or tears off when zone is none", () => {
        let headerEl: HTMLElement | undefined;
        const place = vi.fn().mockReturnValue("new-pane-key");
        const bodyDrop: PaneTabBodyDrop = {
            model: { showOverlay: { _set: vi.fn() } } as any,
            hasBody: () => true,
            place,
        };

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }, { id: "t2" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                bodyDrop={bodyDrop}
                onHeaderEl={(el: any) => { headerEl = el; }}
            />
        ));

        headerEl!.getBoundingClientRect = () => ({
            left: 0, top: 0, right: 200, bottom: 40, width: 200, height: 40, x: 0, y: 0, toJSON: () => {},
        });

        const reg = dropTargetCalls[0];

        // 1. Zone is place: invokes body.place and marks landed
        pillPlacementCalls.zone = { kind: "place", direction: "right" };
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t1", sourceNodeId: "pane-1" } },
            location: { current: { input: { clientX: 180, clientY: 100 } } },
        });
        vi.runAllTimers();
        expect(place).toHaveBeenCalledWith("t1", { kind: "place", direction: "right" });
        expect(markLandedSpy).toHaveBeenCalledWith("t1", "new-pane-key");

        // 2. Zone is none on own pane over body with tear-off offered: marks selfRelease and holds tear-off
        markLandedSpy.mockClear();
        pillPlacementCalls.zone = { kind: "none" };
        tearOffCalls.offered = true;
        currentPayload.val = { kind: "pane-tab", blockId: "t1" };

        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t1", sourceNodeId: "pane-1" } },
            location: { current: { input: { clientX: 50, clientY: 100 } } }, // below header (y=100 > 40)
        });
        expect(currentPayload.val).toEqual({ kind: "pane-tab", blockId: "t1", selfRelease: true });
        expect(tearOffCalls.hold).toBe(1);
    });

    it("1. zone 'place' and layout doesn't take drag: onDrag shows ghost once per direction, again when direction changes", () => {
        let headerEl: HTMLElement | undefined;
        const bodyDrop: PaneTabBodyDrop = {
            model: { showOverlay: { _set: vi.fn() } } as any,
            hasBody: () => true,
            place: vi.fn(),
        };

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }, { id: "t2" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                bodyDrop={bodyDrop}
                onHeaderEl={(el: any) => { headerEl = el; }}
            />
        ));

        headerEl!.getBoundingClientRect = () => ({
            left: 0, top: 0, right: 200, bottom: 40, width: 200, height: 40, x: 0, y: 0, toJSON: () => {},
        });

        const reg = dropTargetCalls[0];
        pillPlacementCalls.takes = false;
        pillPlacementCalls.zone = { kind: "place", direction: "right" };

        let mockTime = 1000;
        const perfSpy = vi.spyOn(performance, "now").mockImplementation(() => mockTime);

        // First drag over "right" place zone shows ghost
        reg.onDrag({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 180, clientY: 100 } } },
        });
        expect(ghostCalls).toHaveLength(1);
        expect(ghostCalls[0][2]).toEqual({ kind: "place", direction: "right" });

        // Drag again with same direction: does NOT call showPillGhost again
        mockTime += 50;
        reg.onDrag({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 185, clientY: 100 } } },
        });
        expect(ghostCalls).toHaveLength(1);

        // Direction changes to "bottom"
        mockTime += 50;
        pillPlacementCalls.zone = { kind: "place", direction: "bottom" };
        reg.onDrag({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 100, clientY: 180 } } },
        });
        expect(ghostCalls).toHaveLength(2);
        expect(ghostCalls[1][2]).toEqual({ kind: "place", direction: "bottom" });

        perfSpy.mockRestore();
    });

    it("2. onDragLeave after place ghost clears the ghost", () => {
        let headerEl: HTMLElement | undefined;
        const bodyDrop: PaneTabBodyDrop = {
            model: { showOverlay: { _set: vi.fn() } } as any,
            hasBody: () => true,
            place: vi.fn(),
        };

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }, { id: "t2" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                bodyDrop={bodyDrop}
                onHeaderEl={(el: any) => { headerEl = el; }}
            />
        ));

        headerEl!.getBoundingClientRect = () => ({
            left: 0, top: 0, right: 200, bottom: 40, width: 200, height: 40, x: 0, y: 0, toJSON: () => {},
        });

        const reg = dropTargetCalls[0];
        pillPlacementCalls.takes = false;
        pillPlacementCalls.zone = { kind: "place", direction: "right" };

        reg.onDrag({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 180, clientY: 100 } } },
        });
        expect(ghostCalls).toHaveLength(1);

        // onDragLeave clears ghost
        expect(clearGhostCalls).toHaveLength(0);
        reg.onDragLeave();
        expect(clearGhostCalls).toHaveLength(1);
    });

    it("3. zone 'join' with pointer over header: header glows; over body it doesn't", async () => {
        let state: any;
        let headerEl: HTMLElement | undefined;
        const bodyDrop: PaneTabBodyDrop = {
            model: { showOverlay: { _set: vi.fn() } } as any,
            hasBody: () => true,
            place: vi.fn(),
        };

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }, { id: "t2" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                bodyDrop={bodyDrop}
                onHeaderEl={(el: any) => { headerEl = el; }}
                onReady={(s: any) => { state = s; }}
            />
        ));

        headerEl!.getBoundingClientRect = () => ({
            left: 0, top: 0, right: 200, bottom: 40, width: 200, height: 40, x: 0, y: 0, toJSON: () => {},
        });

        const reg = dropTargetCalls[0];
        pillPlacementCalls.zone = { kind: "join" };

        let mockTime = 1000;
        const perfSpy = vi.spyOn(performance, "now").mockImplementation(() => mockTime);

        // Pointer over header (y=20 <= 40): header glows (foreignHover is true)
        reg.onDrag({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2", label: "Foreign" } },
            location: { current: { input: { clientX: 50, clientY: 20 } } },
        });
        await Promise.resolve();
        expect(state.foreignHover()).toBe(true);

        // Pointer moves over body (y=100 > 40): header does NOT glow (foreignHover becomes false)
        mockTime += 50;
        reg.onDrag({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2", label: "Foreign" } },
            location: { current: { input: { clientX: 50, clientY: 100 } } },
        });
        await Promise.resolve();
        expect(state.foreignHover()).toBe(false);

        perfSpy.mockRestore();
    });

    it("4. a drop on a 'place' zone sets the drag payload to null, so does an ordinary join drop", () => {
        let headerEl: HTMLElement | undefined;
        const bodyDrop: PaneTabBodyDrop = {
            model: { showOverlay: { _set: vi.fn() } } as any,
            hasBody: () => true,
            place: vi.fn().mockReturnValue("new-pane"),
        };

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }, { id: "t2" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn().mockReturnValue(true)}
                bodyDrop={bodyDrop}
                onHeaderEl={(el: any) => { headerEl = el; }}
            />
        ));

        headerEl!.getBoundingClientRect = () => ({
            left: 0, top: 0, right: 200, bottom: 40, width: 200, height: 40, x: 0, y: 0, toJSON: () => {},
        });

        const reg = dropTargetCalls[0];

        // 1. Drop on place zone sets payload to null
        currentPayload.val = { kind: "pane-tab", blockId: "t2" };
        pillPlacementCalls.zone = { kind: "place", direction: "right" };
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 180, clientY: 100 } } },
        });
        expect(currentPayload.val).toBeNull();

        // 2. Ordinary join drop over header sets payload to null
        currentPayload.val = { kind: "pane-tab", blockId: "t3" };
        pillPlacementCalls.zone = { kind: "join" };
        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t3", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 50, clientY: 20 } } },
        });
        expect(currentPayload.val).toBeNull();
    });

    it("5. a drop with zone 'none' on another pane: nothing docks and the payload becomes null", () => {
        let headerEl: HTMLElement | undefined;
        const onReceiveForeignTab = vi.fn();
        const place = vi.fn();
        const bodyDrop: PaneTabBodyDrop = {
            model: { showOverlay: { _set: vi.fn() } } as any,
            hasBody: () => true,
            place,
        };

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }, { id: "t2" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={onReceiveForeignTab}
                bodyDrop={bodyDrop}
                onHeaderEl={(el: any) => { headerEl = el; }}
            />
        ));

        headerEl!.getBoundingClientRect = () => ({
            left: 0, top: 0, right: 200, bottom: 40, width: 200, height: 40, x: 0, y: 0, toJSON: () => {},
        });

        const reg = dropTargetCalls[0];

        // Released over another pane's body off guides (zone none, sourceNodeId pane-2 != pane-1)
        currentPayload.val = { kind: "pane-tab", blockId: "t2" };
        pillPlacementCalls.zone = { kind: "none" };
        tearOffCalls.offered = false;

        reg.onDrop({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 50, clientY: 100 } } },
        });

        vi.runAllTimers();
        expect(onReceiveForeignTab).not.toHaveBeenCalled();
        expect(place).not.toHaveBeenCalled();
        expect(currentPayload.val).toBeNull();
    });

    it("6. onDrag twice within 30 ms reads the zone once; after 30 ms it reads again", () => {
        let headerEl: HTMLElement | undefined;
        const bodyDrop: PaneTabBodyDrop = {
            model: { showOverlay: { _set: vi.fn() } } as any,
            hasBody: () => true,
            place: vi.fn(),
        };

        render(() => (
            <TestHarness
                tabs={[{ id: "t1" }, { id: "t2" }]}
                getId={(t: any) => t.id}
                paneKey="pane-1"
                onReceiveForeignTab={vi.fn()}
                bodyDrop={bodyDrop}
                onHeaderEl={(el: any) => { headerEl = el; }}
            />
        ));

        headerEl!.getBoundingClientRect = () => ({
            left: 0, top: 0, right: 200, bottom: 40, width: 200, height: 40, x: 0, y: 0, toJSON: () => {},
        });

        const reg = dropTargetCalls[0];
        pillPlacementCalls.zone = { kind: "none" };
        pillPlacementCalls.zoneReads = 0;

        let mockTime = 1000;
        const perfSpy = vi.spyOn(performance, "now").mockImplementation(() => mockTime);

        // First drag: reads zone (zoneReads = 1)
        reg.onDrag({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 50, clientY: 100 } } },
        });
        expect(pillPlacementCalls.zoneReads).toBe(1);

        // Second drag at 1015 ms (< 30 ms later): throttled, zone NOT read again (zoneReads still 1)
        mockTime = 1015;
        reg.onDrag({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 55, clientY: 100 } } },
        });
        expect(pillPlacementCalls.zoneReads).toBe(1);

        // Third drag at 1035 ms (> 30 ms after 1000 ms): reads zone again (zoneReads = 2)
        mockTime = 1035;
        reg.onDrag({
            source: { data: { type: paneTabItemType, blockId: "t2", sourceNodeId: "pane-2" } },
            location: { current: { input: { clientX: 60, clientY: 100 } } },
        });
        expect(pillPlacementCalls.zoneReads).toBe(2);

        perfSpy.mockRestore();
    });
});
