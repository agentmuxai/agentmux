// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A toast's text stays clear of the copy and close buttons on its right edge: the text column may shrink below its
// content, and a long unbroken word (an id, a path) wraps inside it. jsdom has no layout, so the rules are read from
// the stylesheet.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const scss = readFileSync(new URL("./notificationitem.scss", import.meta.url), "utf8").replace(/\r\n/g, "\n");

/** The declarations of the first rule whose selector is exactly `selector`. */
function rule(selector: string): string {
    const at = scss.indexOf(`${selector} {`);
    expect(at, `a rule for ${selector}`).toBeGreaterThanOrEqual(0);
    return scss.slice(at, scss.indexOf("}", at));
}

describe("a toast's text beside its buttons", () => {
    it("lets the text column shrink, so a long word cannot widen it past the card", () => {
        const col = rule(".notification-text");
        expect(col).toMatch(/min-width:\s*0;/);
        expect(col).toMatch(/flex:\s*1 1 auto;/);
    });

    it("wraps a long unbroken word in the title and in the message", () => {
        expect(rule(".notification-title")).toMatch(/overflow-wrap:\s*anywhere;/);
        expect(rule(".notification-message")).toMatch(/overflow-wrap:\s*anywhere;/);
    });

    it("keeps the title's and a title-less message's first line clear of the buttons", () => {
        expect(rule(".notification-title")).toMatch(/padding-right:\s*var\(--corner-reach\);/);
        expect(rule("&:first-child")).toMatch(/padding-right:\s*var\(--corner-reach\);/);
    });

    it("gives the copy, close, pin and lock controls one box, in one row, on the title's first line", () => {
        const top = /top:\s*var\(--corner-top\);/;
        for (const selector of [".close-btn", ".copy-btn", ".pin-btn", ".lock-btn"]) expect(rule(selector), selector).toMatch(top);
        expect(rule(".close-btn")).toMatch(/--ui-close-size:\s*var\(--corner-size\);/);
        expect(scss).toMatch(/\.ui-button \{\s*width:\s*var\(--corner-size\);\s*height:\s*var\(--corner-size\);/);
    });

    it("shares the title's width with the controls only as far as they reach, and more when a pin is there", () => {
        expect(scss).toMatch(/--corner-reach:\s*calc\(/);
        expect(scss).toMatch(/&:has\(\.pin-btn\)/);
    });
});
