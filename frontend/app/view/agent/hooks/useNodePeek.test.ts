// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useNodePeek } from "./useNodePeek";
import * as pointerDragState from "@/app/util/pointer-drag-state";
import { beginDrag, blockHoverPanels, endDrag } from "@/app/drag/drag-session";
import { setOpenMenuAt } from "@/app/util/menu-at-open";

describe("useNodePeek", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => {
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("does not peek before the delay elapses", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(49);
            expect(peek.isPeeking()).toBe(false);
            dispose();
        });
    });

    it("peeks once the delay elapses", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(true);
            dispose();
        });
    });

    it("a leave before the delay elapses cancels the pending peek", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(30);
            peek.handlePeekLeave();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(false);
            dispose();
        });
    });

    it("a leave after peeking has started closes it immediately", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(true);
            peek.handlePeekLeave();
            expect(peek.isPeeking()).toBe(false);
            dispose();
        });
    });

    it("closes when a layout mutation moves the row without a mouseleave", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(true);
            blockHoverPanels();
            expect(peek.isPeeking()).toBe(false);
            dispose();
        });
    });

    it("still opens on a normal hover after a layout mutation", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            blockHoverPanels();
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(true);
            dispose();
        });
    });

    it("defaults to the shared 50ms delay when none is passed", () => {
        createRoot((dispose) => {
            const peek = useNodePeek();
            peek.handlePeekEnter();
            vi.advanceTimersByTime(49);
            expect(peek.isPeeking()).toBe(false);
            vi.advanceTimersByTime(1);
            expect(peek.isPeeking()).toBe(true);
            dispose();
        });
    });

    it("does not start peeking on enter while the primary button is held", () => {
        vi.spyOn(pointerDragState, "isPrimaryButtonDown").mockReturnValue(true);
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(false);
            dispose();
        });
    });

    it("still closes an already-showing peek on leave even while the primary button is held (reagentx P1 on PR #3470 — a frozen leave got stuck open forever)", () => {
        const spy = vi.spyOn(pointerDragState, "isPrimaryButtonDown").mockReturnValue(false);
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(true);

            spy.mockReturnValue(true);
            peek.handlePeekLeave();
            expect(peek.isPeeking()).toBe(false);
            dispose();
        });
    });

    it("does not start peeking if the button goes down during the pending enter delay", () => {
        const spy = vi.spyOn(pointerDragState, "isPrimaryButtonDown").mockReturnValue(false);
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(30);
            spy.mockReturnValue(true);
            vi.advanceTimersByTime(20);
            expect(peek.isPeeking()).toBe(false);
            dispose();
        });
    });

    it("resumes normal enter/leave behavior once the button is released", () => {
        const spy = vi.spyOn(pointerDragState, "isPrimaryButtonDown").mockReturnValue(true);
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(false);

            spy.mockReturnValue(false);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(true);
            dispose();
        });
    });

    // A menu that closes on a click uncovers the row behind it, and the browser reports that row as entered
    // although the pointer never moved onto it (seen with the window-tab colour menu over a transcript).
    describe("a row that came under a pointer still resting where it pressed", () => {
        const HERE = { clientX: 100, clientY: 20 };
        const row = () => document.createElement("div");
        const move = (el: HTMLElement, clientX: number, clientY: number) =>
            el.dispatchEvent(new PointerEvent("pointermove", { clientX, clientY, bubbles: true }));
        // The pointer rests at HERE until told otherwise, as pointer-drag-state.ts would report it.
        const resting = (isResting = true) =>
            vi.spyOn(pointerDragState, "isRestingAtPress").mockImplementation((e) => isResting && e.clientX === HERE.clientX && e.clientY === HERE.clientY);

        it("does not open the peek", () => {
            resting();
            createRoot((dispose) => {
                const peek = useNodePeek(50);
                peek.setRowEl(row());
                peek.handlePeekEnter(HERE);
                vi.advanceTimersByTime(500);
                expect(peek.isPeeking()).toBe(false);
                dispose();
            });
        });

        it("opens it, after the usual delay, once the pointer moves on the row", () => {
            resting();
            createRoot((dispose) => {
                const peek = useNodePeek(50);
                const el = row();
                peek.setRowEl(el);
                peek.handlePeekEnter(HERE);
                // A hand does not hold the mouse dead still: drift that is still resting opens nothing.
                move(el, HERE.clientX, HERE.clientY);
                vi.advanceTimersByTime(500);
                expect(peek.isPeeking()).toBe(false);
                move(el, 140, 24);
                vi.advanceTimersByTime(49);
                expect(peek.isPeeking()).toBe(false);
                vi.advanceTimersByTime(1);
                expect(peek.isPeeking()).toBe(true);
                dispose();
            });
        });

        it("stays shut when the button that uncovered it is released over it", () => {
            resting();
            const releases: (() => void)[] = [];
            vi.spyOn(pointerDragState, "onPrimaryButtonRelease").mockImplementation((cb) => {
                releases.push(cb);
                return () => {};
            });
            createRoot((dispose) => {
                const peek = useNodePeek(50);
                const el = row();
                vi.spyOn(el, "matches").mockReturnValue(true);
                peek.setRowEl(el);
                peek.handlePeekEnter(HERE);
                for (const cb of releases) cb();
                vi.advanceTimersByTime(500);
                expect(peek.isPeeking()).toBe(false);
                dispose();
            });
        });

        it("forgets the wait when the pointer leaves, and opens normally when it comes back", () => {
            const rest = resting();
            createRoot((dispose) => {
                const peek = useNodePeek(50);
                const el = row();
                peek.setRowEl(el);
                peek.handlePeekEnter(HERE);
                peek.handlePeekLeave();
                // A move over the row after the leave (a late event) opens nothing: it no longer listens.
                move(el, 140, 24);
                vi.advanceTimersByTime(500);
                expect(peek.isPeeking()).toBe(false);
                rest.mockReturnValue(false);
                peek.handlePeekEnter({ clientX: 140, clientY: 24 });
                vi.advanceTimersByTime(50);
                expect(peek.isPeeking()).toBe(true);
                dispose();
            });
        });

        it("opens as before for an enter somewhere else, and for a caller that passes no event", () => {
            resting();
            createRoot((dispose) => {
                const peek = useNodePeek(50);
                peek.setRowEl(row());
                peek.handlePeekEnter({ clientX: 300, clientY: 200 });
                vi.advanceTimersByTime(50);
                expect(peek.isPeeking()).toBe(true);
                peek.handlePeekLeave();
                peek.handlePeekEnter();
                vi.advanceTimersByTime(50);
                expect(peek.isPeeking()).toBe(true);
                dispose();
            });
        });
    });

    it("setRowEl/rowEl round-trip the hovered element", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            expect(peek.rowEl()).toBeUndefined();
            const el = document.createElement("div");
            peek.setRowEl(el);
            expect(peek.rowEl()).toBe(el);
            dispose();
        });
    });
});

describe("useNodePeek in the drag mode of a pane or a tab", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => {
        endDrag("cancel");
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("does not peek on an enter while a pane or a tab is dragged", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            beginDrag("pane-tab");
            peek.handlePeekEnter();
            vi.advanceTimersByTime(200);
            expect(peek.isPeeking()).toBe(false);
            dispose();
        });
    });

    it("does not peek when the drag started during the enter delay", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(30);
            beginDrag("tile");
            vi.advanceTimersByTime(200);
            expect(peek.isPeeking()).toBe(false);
            dispose();
        });
    });

    /** The hook mounted and its effects run, as a component's are, before the test moves the drag. */
    function mounted(pointerOnRow: boolean) {
        let peek!: ReturnType<typeof useNodePeek>;
        const dispose = createRoot((d) => {
            peek = useNodePeek(50);
            const row = document.createElement("div");
            vi.spyOn(row, "matches").mockReturnValue(pointerOnRow); // jsdom has no :hover
            peek.setRowEl(row);
            return d;
        });
        return { peek, dispose };
    }

    it("peeks again by itself when the drag ends with the pointer still on the row (a drag sends no enter)", () => {
        const { peek, dispose } = mounted(true);
        const drag = beginDrag("pane-tab");
        peek.handlePeekEnter();
        vi.advanceTimersByTime(100);
        expect(peek.isPeeking()).toBe(false);
        endDrag("drop", drag.dragId);
        vi.advanceTimersByTime(49);
        expect(peek.isPeeking()).toBe(false);
        vi.advanceTimersByTime(1);
        expect(peek.isPeeking()).toBe(true);
        dispose();
    });

    it("does not peek after the drag when the pointer is no longer on the row", () => {
        const { peek, dispose } = mounted(false);
        const drag = beginDrag("tile");
        endDrag("drop", drag.dragId);
        vi.advanceTimersByTime(200);
        expect(peek.isPeeking()).toBe(false);
        dispose();
    });

    it("closes an open peek when a drag starts, and peeks again on an enter after the drag", () => {
        createRoot((dispose) => {
            const peek = useNodePeek(50);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(true);
            const drag = beginDrag("window-tab");
            expect(peek.isPeeking()).toBe(false);
            endDrag("drop", drag.dragId);
            peek.handlePeekEnter();
            vi.advanceTimersByTime(50);
            expect(peek.isPeeking()).toBe(true);
            dispose();
        });
    });
});

describe("useNodePeek and a menu", () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => {
        setOpenMenuAt(null);
        vi.useRealTimers();
    });
    const mount = () => createRoot((dispose) => ({ peek: useNodePeek(50), dispose }));
    const rest = () => vi.advanceTimersByTime(50);

    it("a peek goes when a menu opens, and stays away until the pointer has left and come back", () => {
        const { peek, dispose } = mount();
        peek.handlePeekEnter();
        rest();
        expect(peek.isPeeking()).toBe(true);
        setOpenMenuAt(() => {});
        expect(peek.isPeeking()).toBe(false);
        setOpenMenuAt(null);
        peek.handlePeekEnter();
        rest();
        expect(peek.isPeeking()).toBe(false);
        peek.handlePeekLeave();
        peek.handlePeekEnter();
        rest();
        expect(peek.isPeeking()).toBe(true);
        dispose();
    });

    it("a peek still waiting its delay, or asked for while the menu is open, does not show", () => {
        const { peek, dispose } = mount();
        peek.handlePeekEnter();
        setOpenMenuAt(() => {});
        rest();
        expect(peek.isPeeking()).toBe(false);
        peek.handlePeekLeave();
        peek.handlePeekEnter();
        rest();
        expect(peek.isPeeking()).toBe(false);
        dispose();
    });

    it("a row the pointer was not on peeks as usual once the menu has closed", () => {
        const { peek, dispose } = mount();
        setOpenMenuAt(() => {});
        setOpenMenuAt(null);
        peek.handlePeekEnter();
        rest();
        expect(peek.isPeeking()).toBe(true);
        dispose();
    });
});
