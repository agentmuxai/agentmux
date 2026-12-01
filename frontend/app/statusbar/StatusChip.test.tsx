// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { fireEvent, render } from "@solidjs/testing-library";
import { describe, expect, it, vi } from "vitest";

import { StatusChip } from "./StatusChip";

describe("a status bar chip that acts", () => {
    it("is a real button the keyboard reaches, drawn as a bar item", () => {
        const { container } = render(() => (
            <StatusChip class="status-viewing" aria-label="2 viewing" onClick={() => {}}>
                2 viewing
            </StatusChip>
        ));
        const chip = container.querySelector("button")!;
        expect(chip.getAttribute("type")).toBe("button");
        expect(chip.getAttribute("role")).toBeNull();
        expect([...chip.classList]).toEqual(expect.arrayContaining(["status-bar-item", "clickable", "status-chip", "status-viewing"]));
        chip.focus();
        expect(document.activeElement).toBe(chip);
    });

    it("does not take the keyboard focus on a mouse press, so a click leaves no focus ring", () => {
        const own = vi.fn();
        const act = vi.fn();
        const { container } = render(() => (
            <>
                <input aria-label="where the person types" />
                <StatusChip onMouseDown={own} onClick={act}>
                    Multi Input
                </StatusChip>
            </>
        ));
        const field = container.querySelector("input")!;
        const chip = container.querySelector("button")!;
        field.focus();
        // fireEvent returns false when the default (moving the focus to the button) was prevented.
        expect(fireEvent.mouseDown(chip)).toBe(false);
        expect(own).toHaveBeenCalledTimes(1);
        fireEvent.click(chip);
        expect(act).toHaveBeenCalledTimes(1);
        expect(document.activeElement).toBe(field);
    });

    it("locks while its action runs but never turns the readout into a spinner", async () => {
        let finish!: () => void;
        const act = vi.fn(() => new Promise<void>((r) => (finish = r)));
        const { container } = render(() => <StatusChip onClick={act}>Resume</StatusChip>);
        const chip = container.querySelector("button")!;
        fireEvent.click(chip);
        fireEvent.click(chip);
        expect(act).toHaveBeenCalledTimes(1);
        // Past the kit's spinner delay (PENDING_SPINNER_DELAY_MS).
        await new Promise((r) => setTimeout(r, 250));
        expect(chip.querySelector(".ui-button-spinner")).toBeNull();
        expect(chip.textContent).toBe("Resume");
        finish();
    });
});
