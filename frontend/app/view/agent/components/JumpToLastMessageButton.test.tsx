// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { JumpPhase } from "../hooks/walk-back";
import { JumpToLastMessageButton } from "./JumpToLastMessageButton";

afterEach(cleanup);

describe("JumpToLastMessageButton", () => {
    it("is an icon-only button with an accessible label, tooltip and the previous action", () => {
        const onClick = vi.fn();
        const { container } = render(() => <JumpToLastMessageButton onClick={onClick} />);
        const button = container.querySelector("button.agent-jump-last-message") as HTMLButtonElement;
        expect(button).not.toBeNull();
        expect(button.textContent).toBe("");
        expect(button.getAttribute("aria-label")).toBe("Jump to your last message");
        expect(button.getAttribute("data-hover-tip")).toContain("Jump to your last message");
        fireEvent.click(button);
        expect(onClick).toHaveBeenCalledTimes(1);
    });

    it("keeps focus where it was on a pointer press and still activates from the keyboard", () => {
        const input = document.createElement("input");
        document.body.appendChild(input);
        input.focus();
        const onClick = vi.fn();
        const { container } = render(() => <JumpToLastMessageButton onClick={onClick} />);
        const button = container.querySelector("button.agent-jump-last-message") as HTMLButtonElement;
        const down = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
        button.dispatchEvent(down);
        expect(down.defaultPrevented).toBe(true);
        expect(document.activeElement).toBe(input);
        button.focus();
        fireEvent.click(button);
        expect(onClick).toHaveBeenCalledTimes(1);
        input.remove();
    });

    it("prevents the mouse-down default for mouse pointers so a click does not move focus, but not for touch/pen", () => {
        const onClick = vi.fn();
        const { container } = render(() => <JumpToLastMessageButton onClick={onClick} />);
        const button = container.querySelector("button.agent-jump-last-message") as HTMLButtonElement;
        const mouse = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
        button.dispatchEvent(mouse);
        expect(mouse.defaultPrevented).toBe(true);

        const penDown = new Event("mousedown", { bubbles: true, cancelable: true });
        Object.defineProperty(penDown, "pointerType", { value: "pen" });
        button.dispatchEvent(penDown);
        expect(penDown.defaultPrevented).toBe(false);

        const touchDown = new Event("mousedown", { bubbles: true, cancelable: true });
        Object.defineProperty(touchDown, "pointerType", { value: "touch" });
        button.dispatchEvent(touchDown);
        expect(touchDown.defaultPrevented).toBe(false);
        fireEvent.click(button);
        expect(onClick).toHaveBeenCalledTimes(1);
    });

    it("stays and says there is no earlier message when the marked one is the oldest", () => {
        const onClick = vi.fn();
        const { container } = render(() => <JumpToLastMessageButton atOldest={() => true} onClick={onClick} />);
        const button = container.querySelector("button.agent-jump-last-message") as HTMLButtonElement;
        expect(button.getAttribute("aria-disabled")).toBe("true");
        expect(button.getAttribute("aria-label")).toBe("No earlier message");
        expect(button.getAttribute("data-hover-tip")).toBe("No earlier message");
        fireEvent.click(button);
        expect(onClick).not.toHaveBeenCalled();
    });

    // A `disabled` button hears no mouse-down, and the browser then gives the focus to the pane around it.
    it("leaves the focus where it was also when there is no earlier message", () => {
        const [atOldest, setAtOldest] = createSignal(false);
        const { container } = render(() => <JumpToLastMessageButton atOldest={atOldest} onClick={() => setAtOldest(true)} />);
        const button = container.querySelector("button.agent-jump-last-message") as HTMLButtonElement;
        button.focus();
        fireEvent.click(button);
        expect(button.disabled).toBe(false);
        expect(document.activeElement).toBe(button);

        const down = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
        button.dispatchEvent(down);
        expect(down.defaultPrevented).toBe(true);
    });

    it("shows a spinner while it waits for earlier messages and still counts presses; a failed read says so and invites another", () => {
        const onClick = vi.fn();
        const [phase, setPhase] = createSignal<JumpPhase>("looking");
        const { container } = render(() => <JumpToLastMessageButton phase={phase} onClick={onClick} />);
        const button = container.querySelector("button.agent-jump-last-message") as HTMLButtonElement;
        expect(button.querySelector(".fa-spinner")).not.toBeNull();
        expect(button.querySelector(".fa-arrow-up")).toBeNull();
        expect(button.getAttribute("aria-label")).toBe("Loading earlier messages…");
        expect(button.hasAttribute("aria-disabled")).toBe(false);
        fireEvent.click(button);
        fireEvent.click(button);
        expect(onClick).toHaveBeenCalledTimes(2);

        setPhase("failed");
        expect(button.querySelector(".fa-spinner")).toBeNull();
        expect(button.querySelector(".fa-arrow-up")).not.toBeNull();
        expect(button.getAttribute("aria-label")).toBe("Couldn't load earlier messages. Press again to retry.");
        fireEvent.click(button);
        expect(onClick).toHaveBeenCalledTimes(3);

        setPhase("idle");
        expect(button.getAttribute("aria-label")).toBe("Jump to your last message");
    });

    it("shows no tip while the note over the transcript says the same", () => {
        const [phase, setPhase] = createSignal<JumpPhase>("end");
        const { container } = render(() => <JumpToLastMessageButton atOldest={() => true} phase={phase} onClick={() => {}} />);
        const button = container.querySelector("button.agent-jump-last-message") as HTMLButtonElement;
        expect(button.hasAttribute("data-hover-tip")).toBe(false);
        expect(button.getAttribute("aria-label")).toBe("No earlier message");
        setPhase("idle"); // the note has gone by itself
        expect(button.getAttribute("data-hover-tip")).toBe("No earlier message");
    });
});
