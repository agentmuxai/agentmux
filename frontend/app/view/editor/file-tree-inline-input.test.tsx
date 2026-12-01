// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { InlineInput } from "./file-tree-inline-input";

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
    cleanup();
    vi.useRealTimers();
});

const mount = (keepFocusMs?: number) => {
    const events: string[] = [];
    const { container } = render(() => (
        <InlineInput
            initialValue=""
            placeholder="file name"
            keepFocusMs={keepFocusMs}
            onConfirm={(v) => events.push(`confirm ${v}`)}
            onCancel={() => events.push("cancel")}
        />
    ));
    return { events, input: container.querySelector("input") as HTMLInputElement };
};

describe("a new entry's box that holds the focus for a moment", () => {
    it("takes the focus back when it is lost right after it appears with nothing typed", () => {
        const { events, input } = mount(400);
        expect(document.activeElement).toBe(input);
        // The menu that opened it closes, and focus goes to the page.
        input.blur();
        vi.advanceTimersByTime(10);
        expect(events).toEqual([]);
        expect(document.activeElement).toBe(input);
    });

    it("ends on a blur after that moment, as a click elsewhere does", () => {
        const { events, input } = mount(400);
        vi.advanceTimersByTime(500);
        input.blur();
        vi.advanceTimersByTime(10);
        expect(events).toEqual(["cancel"]);
    });

    it("confirms a name typed in that moment when it loses the focus", () => {
        const { events, input } = mount(400);
        input.value = "a.ts";
        fireEvent.input(input);
        input.blur();
        expect(events).toEqual(["confirm a.ts"]);
    });

    it("still ends on Escape in that moment", () => {
        const { events, input } = mount(400);
        fireEvent.keyDown(input, { key: "Escape" });
        expect(events).toEqual(["cancel"]);
    });

    it("is unchanged when it is not asked to hold the focus (a rename)", () => {
        const { events, input } = mount();
        input.blur();
        expect(events).toEqual(["cancel"]);
    });
});
