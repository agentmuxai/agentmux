// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The drag mode of a pane or a tab, and the one guard every hover panel asks (drag-session.ts): no hover panel opens
// from the start of an element drag to the end of its session, whichever way it ends.

import { afterEach, describe, expect, it, vi } from "vitest";
import {
    beginDrag,
    blockHoverPanels,
    elementDragActive,
    ELEMENT_DRAG_KINDS,
    endDrag,
    hoverPanelMayOpen,
    markReleased,
    onHoverPanelsBlocked,
    type DragEndReason,
    type DragKind,
} from "./drag-session";

afterEach(() => endDrag("cancel"));

const OTHER_KINDS: DragKind[] = ["files", "drone-kind", "list-item"];
const END_REASONS: DragEndReason[] = ["drop", "cancel", "dragend", "button-up", "unobserved"];

describe("the guard", () => {
    it("lets a hover panel open when nothing is dragged", () => {
        expect(elementDragActive()).toBe(false);
        expect(hoverPanelMayOpen()).toBe(true);
    });

    it.each(ELEMENT_DRAG_KINDS)("refuses every hover panel while a %s drag is underway", (kind) => {
        beginDrag(kind);
        expect(elementDragActive()).toBe(true);
        expect(hoverPanelMayOpen()).toBe(false);
    });

    it.each(OTHER_KINDS)("does not close hover panels for a %s drag, which has no drop guides under a panel", (kind) => {
        beginDrag(kind);
        expect(hoverPanelMayOpen()).toBe(true);
    });

    it.each(END_REASONS)("allows a hover panel again once the drag has ended with %s", (reason) => {
        for (const kind of ELEMENT_DRAG_KINDS) {
            const s = beginDrag(kind);
            expect(hoverPanelMayOpen()).toBe(false);
            endDrag(reason, s.dragId);
            expect(hoverPanelMayOpen()).toBe(true);
        }
    });

    it("holds through the source's release until the session itself ends: a tear-off over another window is still a drag", () => {
        beginDrag("pane-tab");
        markReleased();
        expect(hoverPanelMayOpen()).toBe(false);
        endDrag("dragend");
        expect(hoverPanelMayOpen()).toBe(true);
    });

    it("a drag that begins over a stranded one ends the old one and holds the mode for the new one", () => {
        beginDrag("tile");
        beginDrag("doc-tab");
        expect(hoverPanelMayOpen()).toBe(false);
        endDrag("drop");
        expect(hoverPanelMayOpen()).toBe(true);
    });

    it("a late end of an old drag does not end the mode of the next one", () => {
        const old = beginDrag("tile");
        const next = beginDrag("pane-tab");
        endDrag("dragend", old.dragId);
        expect(hoverPanelMayOpen()).toBe(false);
        endDrag("dragend", next.dragId);
        expect(hoverPanelMayOpen()).toBe(true);
    });
});

describe("what is open when the mode starts", () => {
    it("tells the panels, once, when an element drag starts, and not for a drag that has no guides to hide", () => {
        const closed = vi.fn();
        const off = onHoverPanelsBlocked(closed);
        beginDrag("files");
        beginDrag("list-item");
        expect(closed).not.toHaveBeenCalled();
        beginDrag("pane-tab");
        expect(closed).toHaveBeenCalledTimes(1);
        off();
        beginDrag("tile");
        expect(closed).toHaveBeenCalledTimes(1);
    });

    it("notifies hover panels when a layout mutation moves their trigger without a leave", () => {
        const closed = vi.fn();
        const off = onHoverPanelsBlocked(closed);
        blockHoverPanels();
        expect(closed).toHaveBeenCalledOnce();
        off();
    });

    it("tells them after the mode is on, so a panel that asks the guard from its handler is refused", () => {
        let mayOpenInHandler: boolean | undefined;
        const off = onHoverPanelsBlocked(() => (mayOpenInHandler = hoverPanelMayOpen()));
        beginDrag("window-tab");
        off();
        expect(mayOpenInHandler).toBe(false);
    });
});
