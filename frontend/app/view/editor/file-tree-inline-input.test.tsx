// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { InlineInput } from "./file-tree-inline-input";

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
    // Let go of any button a test left down.
    fireEvent.pointerUp(window);
    cleanup();
    vi.useRealTimers();
});

const mount = (keepFocusWhilePressed: boolean) => {
    const events: string[] = [];
    const { container } = render(() => (
        <InlineInput
            initialValue=""
            placeholder="file name"
            keepFocusWhilePressed={keepFocusWhilePressed}
            onConfirm={(v) => events.push(`confirm ${v}`)}
            onCancel={() => events.push("cancel")}
        />
    ));
    return { events, input: container.querySelector("input") as HTMLInputElement };
};

describe("a new entry's box that appears while a pointer button is down", () => {
    it("takes the focus back when the press's own mousedown moves it, and stays", () => {
        fireEvent.pointerDown(window);
        const { events, input } = mount(true);
        expect(document.activeElement).toBe(input);
        input.blur();
        vi.advanceTimersByTime(10);
        expect(events).toEqual([]);
        expect(document.activeElement).toBe(input);
    });

    it("ends on a blur once the button is up, as a click elsewhere does", () => {
        fireEvent.pointerDown(window);
        const { events, input } = mount(true);
        fireEvent.pointerUp(window);
        input.blur();
        expect(events).toEqual(["cancel"]);
    });

    it("ends on a blur caused by a later press, after the first one was let go (a click elsewhere)", () => {
        fireEvent.pointerDown(window);
        const { events, input } = mount(true);
        fireEvent.pointerUp(window);
        // The person presses somewhere else: pointerdown comes before the mousedown that moves the focus.
        fireEvent.pointerDown(window);
        input.blur();
        expect(events).toEqual(["cancel"]);
    });

    it("confirms a name typed during the press when it loses the focus", () => {
        fireEvent.pointerDown(window);
        const { events, input } = mount(true);
        input.value = "a.ts";
        fireEvent.input(input);
        input.blur();
        expect(events).toEqual(["confirm a.ts"]);
    });

    it("still ends on Escape during the press", () => {
        fireEvent.pointerDown(window);
        const { events, input } = mount(true);
        fireEvent.keyDown(input, { key: "Escape" });
        expect(events).toEqual(["cancel"]);
    });
});

describe("a box that appears with no button down (opened by the keyboard), or that does not ask", () => {
    it("ends on a blur at once", () => {
        const { events, input } = mount(true);
        input.blur();
        expect(events).toEqual(["cancel"]);
    });

    it("is unchanged when it is not asked to hold the focus (a rename), even during a press", () => {
        fireEvent.pointerDown(window);
        const { events, input } = mount(false);
        input.blur();
        expect(events).toEqual(["cancel"]);
    });
});
