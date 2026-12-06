// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { fitToWidth } from "@/app/element/width-fit";
import { barOverrun, FIT_ORDER, FIT_TIERS, ROW_TIERS } from "./status-bar-fit";

describe("the fit tiers", () => {
    // jsdom has no layout: the bar overflows while its `data-fit` is not yet one of `fits`.
    const barFittingFrom = (fits: string[]) => {
        const bar = document.createElement("div");
        Object.defineProperty(bar, "scrollWidth", { get: () => (fits.includes(bar.getAttribute("data-fit") ?? "") ? 100 : 300) });
        Object.defineProperty(bar, "clientWidth", { get: () => 100 });
        return bar;
    };

    it("gives up the least first: short forms, then the slots that drop at 0, then rows, then the shed tiers", () => {
        expect([...FIT_ORDER]).toEqual(["short", "low", "rows", "1", "2", "3", "4"]);
        expect(FIT_TIERS).toEqual([...FIT_ORDER]);
        expect(ROW_TIERS).toEqual(["rows", "1", "2", "3", "4"]);
    });

    it("stops at the first step the content fits: short forms before anything is hidden, hiding before a row", () => {
        const short = barFittingFrom(["short", "low", "rows", "1", "2", "3", "4"]);
        fitToWidth(short, FIT_TIERS);
        expect(short.getAttribute("data-fit")).toBe("short");
        const low = barFittingFrom(["low", "rows", "1", "2", "3", "4"]);
        fitToWidth(low, FIT_TIERS);
        expect(low.getAttribute("data-fit")).toBe("low");
        const rows = barFittingFrom(["rows", "1", "2", "3", "4"]);
        fitToWidth(rows, FIT_TIERS);
        expect(rows.getAttribute("data-fit")).toBe("rows");
    });

    it("goes on to the next tier when that is not enough, and leaves the bar whole when it fits", () => {
        const next = barFittingFrom(["1", "2", "3", "4"]);
        fitToWidth(next, FIT_TIERS);
        expect(next.getAttribute("data-fit")).toBe("1");
        const whole = barFittingFrom(["", "short", "low", "rows", "1", "2", "3", "4"]);
        fitToWidth(whole, FIT_TIERS);
        expect(whole.hasAttribute("data-fit")).toBe(false);
    });

    it("sheds only when the bar is taller than its rows allow: the overrun is the height the cap cuts off", () => {
        const tall = (scroll: number, client: number) => {
            const bar = document.createElement("div");
            Object.defineProperty(bar, "scrollHeight", { get: () => scroll });
            Object.defineProperty(bar, "clientHeight", { get: () => client });
            return bar;
        };
        expect(barOverrun(tall(70, 70))).toBe(0);
        expect(barOverrun(tall(71, 70))).toBe(0); // a pixel of rounding
        expect(barOverrun(tall(92, 70))).toBe(22);
    });
});
