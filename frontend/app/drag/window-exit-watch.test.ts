// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const escape = vi.hoisted(() => ({ cancelled: false, asked: [] as string[] }));
vi.mock("./native-cancel", () => ({
    endedByEscape: async (effect: string) => {
        escape.asked.push(effect);
        return escape.cancelled;
    },
}));

import { watchDragWindowExit } from "./window-exit-watch";

function fire(type: string, init: { relatedTarget?: EventTarget | null; dropEffect?: string } = {}): void {
    const e = new Event(type, { bubbles: true });
    Object.defineProperty(e, "relatedTarget", { value: init.relatedTarget ?? null });
    if (init.dropEffect !== undefined) Object.defineProperty(e, "dataTransfer", { value: { dropEffect: init.dropEffect } });
    document.dispatchEvent(e);
}

const handlers = () => ({ left: vi.fn(), entered: vi.fn(), cancelled: vi.fn(), stopped: vi.fn() });
const settled = () => new Promise((r) => setTimeout(r, 0));

describe("watchDragWindowExit", () => {
    let stop: (() => void) | undefined;
    beforeEach(() => {
        escape.cancelled = false;
        escape.asked.length = 0;
    });
    afterEach(() => stop?.());

    it("reads a dragleave to nowhere as the pointer leaving the window, and a dragenter from nowhere as it coming back", () => {
        const on = handlers();
        stop = watchDragWindowExit(on);
        // Between two elements of the page: neither.
        fire("dragleave", { relatedTarget: document.body });
        fire("dragenter", { relatedTarget: document.body });
        expect(on.left).not.toHaveBeenCalled();
        expect(on.entered).not.toHaveBeenCalled();

        fire("dragleave");
        expect(on.left).toHaveBeenCalledTimes(1);
        expect(on.entered).not.toHaveBeenCalled();
        fire("dragenter");
        expect(on.entered).toHaveBeenCalledTimes(1);
        expect(on.left).toHaveBeenCalledTimes(1);
    });

    it("ends with the drag's own dragend: a drop that was taken cancels nothing, and nothing is heard after it", async () => {
        const on = handlers();
        stop = watchDragWindowExit(on);
        fire("dragend", { dropEffect: "move" });
        await settled();
        expect(on.stopped).toHaveBeenCalledTimes(1);
        expect(escape.asked).toEqual([]);
        expect(on.cancelled).not.toHaveBeenCalled();
        fire("dragleave");
        fire("dragenter");
        expect(on.left).not.toHaveBeenCalled();
        expect(on.entered).not.toHaveBeenCalled();
    });

    it("a dragend with no drop effect is a cancel only when Escape ended the drag", async () => {
        const released = handlers();
        stop = watchDragWindowExit(released);
        fire("dragend", { dropEffect: "none" });
        await settled();
        expect(escape.asked).toEqual(["none"]);
        expect(released.cancelled).not.toHaveBeenCalled();
        expect(released.stopped).toHaveBeenCalledTimes(1);

        escape.cancelled = true;
        const escaped = handlers();
        stop = watchDragWindowExit(escaped);
        fire("dragend", { dropEffect: "none" });
        // The listeners are gone before the answer about Escape comes.
        expect(escaped.stopped).toHaveBeenCalledTimes(1);
        expect(escaped.cancelled).not.toHaveBeenCalled();
        await settled();
        expect(escaped.cancelled).toHaveBeenCalledTimes(1);
    });

    it("stops when asked: the listeners go, and the caller is told", () => {
        const on = handlers();
        stop = watchDragWindowExit(on);
        stop();
        expect(on.stopped).toHaveBeenCalledTimes(1);
        fire("dragleave");
        fire("dragend", { dropEffect: "none" });
        expect(on.left).not.toHaveBeenCalled();
        expect(escape.asked).toEqual([]);
    });
});
