// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

// gesture.ts: the one place that says which gestures are in progress, read from each gesture's own state.

import { createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";
import { ALL_DRAG_KINDS, beginDrag, endDrag, endReleasedSession, markEscaped, markReleased, type DragEndReason } from "./drag-session";
import { GESTURE_KINDS, gestureOn, gestureSource, gesturesOn, onGesture } from "./gesture";

const undo: (() => void)[] = [];
/** A gesture's state, named as a source of `kind` for the length of the test. */
function sourceOf(kind: "pane-drag" | "splitter" | "window-resize") {
    const [on, set] = createSignal(false);
    undo.push(gestureSource(kind, on));
    return set;
}

afterEach(() => {
    endDrag("cancel");
    for (const stop of undo.splice(0)) stop();
});

describe("a gesture named by its own state", () => {
    it("is off at rest, for every kind and for any", () => {
        expect(gesturesOn()).toEqual([]);
        expect(gestureOn()).toBe(false);
    });

    it("is on while its state says so, as its kind and as any gesture", () => {
        for (const kind of ["pane-drag", "splitter", "window-resize"] as const) {
            const set = sourceOf(kind);
            set(true);
            expect(gesturesOn(), kind).toEqual([kind]);
            expect(gestureOn(), kind).toBe(true);
            set(false);
            expect(gesturesOn(), kind).toEqual([]);
            expect(gestureOn(), kind).toBe(false);
        }
    });

    it("is on while any of its kind is: two layouts, one after the other", () => {
        const first = sourceOf("splitter");
        const second = sourceOf("splitter");
        first(true);
        second(true);
        first(false);
        expect(gestureOn("splitter")).toBe(true);
        second(false);
        expect(gestureOn("splitter")).toBe(false);
    });

    it("stops counting once it is taken away, even left on (a layout that is gone)", () => {
        const [on, set] = createSignal(false);
        const remove = gestureSource("pane-drag", on);
        set(true);
        expect(gestureOn("pane-drag")).toBe(true);
        remove();
        expect(gestureOn("pane-drag")).toBe(false);
        expect(gestureOn()).toBe(false);
    });
});

describe("a drag session as a gesture", () => {
    const inApp = ALL_DRAG_KINDS.filter((kind) => kind !== "files");

    it("is on from the start of every in-app drag to the end of its session, whatever ends it", () => {
        const ends: DragEndReason[] = ["drop", "cancel", "dragend", "button-up", "unobserved"];
        for (const kind of inApp) {
            for (const reason of ends) {
                beginDrag(kind);
                expect(gesturesOn(), `${kind} begun`).toEqual(["drag"]);
                endDrag(reason);
                expect(gestureOn(), `${kind} after ${reason}`).toBe(false);
            }
        }
    });

    it("stays on after the source's release and after Escape, until the session ends", () => {
        for (const kind of inApp) {
            beginDrag(kind);
            markEscaped();
            markReleased();
            expect(gestureOn("drag"), kind).toBe(true);
            endReleasedSession("dragend");
            expect(gestureOn("drag"), kind).toBe(false);
        }
    });

    it("ends with a drag whose end the window never saw: the next press, or the window's dragend", () => {
        for (const kind of inApp) {
            for (const lost of ["pointerdown", "dragend"]) {
                beginDrag(kind);
                expect(gestureOn("drag")).toBe(true);
                window.dispatchEvent(new Event(lost));
                expect(gestureOn("drag"), `${kind} after ${lost}`).toBe(false);
            }
        }
    });

    it("is not one for files dragged in from outside the app", () => {
        beginDrag("files");
        expect(gestureOn()).toBe(false);
        expect(gesturesOn()).toEqual([]);
    });
});

describe("onGesture", () => {
    it("tells the first begin and the last end of a kind, once each", () => {
        const told: boolean[] = [];
        undo.push(onGesture("splitter", (on) => told.push(on)));
        const first = sourceOf("splitter");
        const second = sourceOf("splitter");
        first(true);
        second(true);
        first(false);
        expect(told).toEqual([true]);
        second(false);
        expect(told).toEqual([true, false]);
    });

    it("says nothing of another kind, and nothing after it is stopped", () => {
        const told: boolean[] = [];
        const stop = onGesture("splitter", (on) => told.push(on));
        sourceOf("window-resize")(true);
        beginDrag("tile");
        expect(told).toEqual([]);
        stop();
        sourceOf("splitter")(true);
        expect(told).toEqual([]);
    });

    it("with no kind, tells when any gesture begins and when none is left", () => {
        const told: boolean[] = [];
        undo.push(onGesture(undefined, (on) => told.push(on)));
        const resize = sourceOf("window-resize");
        resize(true);
        beginDrag("pane-tab");
        resize(false);
        expect(told).toEqual([true]);
        endDrag("drop");
        expect(told).toEqual([true, false]);
    });

    it("lists every kind it can tell of", () => {
        expect([...GESTURE_KINDS].sort()).toEqual(["drag", "pane-drag", "splitter", "window-resize"]);
    });
});
