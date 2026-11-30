// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The mark on an opened place (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md D10, G13).

import { afterEach, describe, expect, it, vi } from "vitest";
import { focusOnOpen } from "@/util/focusutil";
import { markPlace } from "./place-mark";

function pane(): { row: HTMLElement; search: HTMLInputElement } {
    document.body.innerHTML = '<div data-blockid="b1"><input id="search"><div id="row">Engine</div></div>';
    return { row: document.getElementById("row")!, search: document.getElementById("search") as HTMLInputElement };
}

afterEach(() => {
    vi.useRealTimers();
    document.dispatchEvent(new KeyboardEvent("keydown"));
    document.body.innerHTML = "";
});

describe("markPlace", () => {
    it("holds a static outline for three seconds, then takes it off", () => {
        vi.useFakeTimers();
        const { row } = pane();
        markPlace(row);
        expect(row.classList.contains("deeplink-place-mark")).toBe(true);
        vi.advanceTimersByTime(2900);
        expect(row.classList.contains("deeplink-place-mark")).toBe(true);
        vi.advanceTimersByTime(200);
        expect(row.classList.contains("deeplink-place-mark")).toBe(false);
    });

    it("takes focus only when asked, and keeps it when the pane's own field asks to focus a moment later", async () => {
        const { row, search } = pane();
        markPlace(row);
        expect(document.activeElement).not.toBe(row);
        markPlace(row, { focus: true });
        expect(document.activeElement).toBe(row);
        focusOnOpen(search);
        await Promise.resolve();
        expect(document.activeElement).toBe(row);
    });

    it("lets the person move focus at once: a press on a field ends the hold", async () => {
        const { row, search } = pane();
        markPlace(row, { focus: true });
        search.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        focusOnOpen(search);
        await Promise.resolve();
        expect(document.activeElement).toBe(search);
    });

    it("lets focus go where it will once the mark ends", async () => {
        vi.useFakeTimers();
        const { row, search } = pane();
        markPlace(row, { focus: true });
        vi.advanceTimersByTime(3000);
        focusOnOpen(search);
        await Promise.resolve();
        expect(document.activeElement).toBe(search);
    });
});
