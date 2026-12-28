// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MessageJumpButtons } from "./MessageJumpButtons";

afterEach(cleanup);

const setup = (away = true) => {
    const [showNext, setShowNext] = createSignal(away);
    const onPrevious = vi.fn();
    const onNext = vi.fn();
    const { container } = render(() => <MessageJumpButtons onPrevious={onPrevious} onNext={onNext} showNext={showNext} />);
    return {
        buttons: () => [...container.querySelectorAll("button")],
        up: () => container.querySelector<HTMLButtonElement>(".agent-jump-last-message")!,
        next: () => container.querySelector<HTMLButtonElement>(".agent-jump-next-message"),
        setShowNext,
        onPrevious,
        onNext,
    };
};

describe("MessageJumpButtons", () => {
    it("draws Next directly before Up, and only while the person is on an older message", () => {
        const t = setup(false);
        expect(t.buttons()).toEqual([t.up()]);
        const up = t.up();
        t.setShowNext(true);
        expect(t.buttons()).toEqual([t.next(), up]);
        t.setShowNext(false);
        expect(t.buttons()).toEqual([up]);
    });

    it("names Next, says its key, and goes to the next message", () => {
        const t = setup();
        expect(t.next()!.getAttribute("aria-label")).toBe("Go to your next message");
        expect(t.next()!.getAttribute("data-hover-tip")).toMatch(/^Go to your next message.*\S/);
        fireEvent.click(t.next()!);
        expect([t.onNext.mock.calls.length, t.onPrevious.mock.calls.length]).toEqual([1, 0]);
    });

    it("says so when its next step is to the end", () => {
        const [toEnd, setToEnd] = createSignal(false);
        const { container } = render(() => <MessageJumpButtons onPrevious={() => {}} onNext={() => {}} showNext={() => true} nextIsEnd={toEnd} />);
        const next = container.querySelector(".agent-jump-next-message")!;
        setToEnd(true);
        expect(container.querySelector(".agent-jump-next-message")).toBe(next);
        expect(next.getAttribute("aria-label")).toBe("To the end");
        expect(next.getAttribute("data-hover-tip")).toMatch(/^To the end.*\S/);
        setToEnd(false);
        expect(next.getAttribute("aria-label")).toBe("Go to your next message");
    });

    it("hands the keyboard focus to Up when Next goes, and takes it from nothing else", () => {
        const t = setup();
        t.next()!.focus();
        t.setShowNext(false);
        expect(document.activeElement).toBe(t.up());

        const box = document.createElement("textarea");
        document.body.appendChild(box);
        t.setShowNext(true);
        box.focus();
        t.setShowNext(false);
        expect(document.activeElement).toBe(box);
        box.remove();
    });

    it("leaves the focus where it is on a mouse press on Next", () => {
        const t = setup();
        const down = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
        t.next()!.dispatchEvent(down);
        expect(down.defaultPrevented).toBe(true);
    });
});
