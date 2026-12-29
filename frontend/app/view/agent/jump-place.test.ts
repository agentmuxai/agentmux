// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import { focusArrow, focusedArrow, HIGHEST_JUMP_PLACE, jumpPlaceOf, markIsInView, registerJumpArrow, underJumpArrow } from "./jump-place";

const forget: (() => void)[] = [];
afterEach(() => {
    forget.splice(0).forEach((f) => f());
    document.body.replaceChildren();
});

const at = (el: Element, right: number, bottom: number, width = 10) =>
    (el.getBoundingClientRect = () => ({ right, bottom, width }) as DOMRect);

/** A conversation 400 by 300 whose arrow ends `right` and `bottom` screen px from the pane's corner. */
function conversation(id: string, right: number, bottom: number, zoom = 1): HTMLElement {
    const pane = document.createElement("div");
    pane.className = "agent-view";
    pane.innerHTML = `<div class="agent-composer-strip"><button class="agent-jump-next-message"></button><button class="agent-jump-last-message"></button></div><div class="agent-composer-region"></div>`;
    document.body.append(pane);
    at(pane, 400, 300);
    const strip = pane.querySelector<HTMLElement>(".agent-composer-strip")!;
    Object.defineProperty(strip, "offsetWidth", { value: 200 });
    at(strip, 400, 300, 200 * zoom);
    const up = pane.querySelector<HTMLElement>(".agent-jump-last-message")!;
    at(up, 400 - right, 300 - bottom);
    forget.push(registerJumpArrow(id, up));
    return pane;
}

describe("where a conversation shows its Up arrow", () => {
    it("is told from the pane's right and bottom edges, in px of the zoom it is drawn at", () => {
        conversation("a", 80, 40);
        conversation("b", 128, 64, 1.6);
        expect(jumpPlaceOf("a")).toEqual({ right: 80, bottom: 40 });
        expect(jumpPlaceOf("b")).toEqual({ right: 80, bottom: 40 });
    });

    it("goes no higher than a message of a few lines, however much is under it", () => {
        conversation("a", 80, 250);
        expect(jumpPlaceOf("a")).toEqual({ right: 80, bottom: HIGHEST_JUMP_PLACE });
    });

    it("is unknown while the conversation shows no arrow, or is not laid out", () => {
        expect(jumpPlaceOf("a")).toBeUndefined();
        conversation("b", 80, 40, 0);
        expect(jumpPlaceOf("b")).toBeUndefined();
    });

    it("is not forgotten when an arrow that was drawn again took over from the one that goes", () => {
        conversation("a", 80, 40);
        conversation("a", 90, 40);
        forget.shift()!();
        expect(jumpPlaceOf("a")?.right).toBe(90);
    });

    it("names what is under it, whose height moves it", () => {
        const pane = conversation("a", 80, 40);
        expect(underJumpArrow("a")).toBe(pane.querySelector(".agent-composer-region"));
    });
});

describe("the keyboard's place on the arrows when the other view takes over", () => {
    const frame = () => new Promise((r) => requestAnimationFrame(() => r(undefined)));

    it("stays on the same arrow", async () => {
        const [a, b] = [conversation("a", 80, 40), conversation("b", 80, 40)];
        for (const arrow of [".agent-jump-next-message", ".agent-jump-last-message"]) {
            a.querySelector<HTMLElement>(arrow)!.focus();
            focusArrow("b", focusedArrow());
            await frame();
            expect(document.activeElement).toBe(b.querySelector(arrow));
        }
    });

    it("goes to Up where there is no Next", async () => {
        const [a, b] = [conversation("a", 80, 40), conversation("b", 80, 40)];
        b.querySelector(".agent-jump-next-message")!.remove();
        a.querySelector<HTMLElement>(".agent-jump-next-message")!.focus();
        focusArrow("b", focusedArrow());
        await frame();
        expect(document.activeElement).toBe(b.querySelector(".agent-jump-last-message"));
    });

    it("is left alone when it was not on an arrow", async () => {
        conversation("a", 80, 40);
        const box = document.createElement("textarea");
        document.body.append(box);
        box.focus();
        focusArrow("a", focusedArrow());
        await frame();
        expect(document.activeElement).toBe(box);
    });
});

describe("whether a tab has its marked message in view", () => {
    const listed = (top?: number) => {
        const list = document.createElement("div");
        list.className = "agent-document";
        list.innerHTML = `<div data-node-id="m" class="${top === undefined ? "" : "agent-jump-target"}"></div>`;
        conversation("a", 80, 40).prepend(list);
        list.getBoundingClientRect = () => ({ top: 100, bottom: 200 }) as DOMRect;
        list.firstElementChild!.getBoundingClientRect = () => ({ top }) as DOMRect;
        return markIsInView("a");
    };

    it.each([
        ["at the top", 100, true],
        ["further down", 180, true],
        ["above", -3900, false],
        ["below", 200, false],
        ["not drawn yet", undefined, false],
    ])("%s", (_where, top, expected) => expect(listed(top)).toBe(expected));

    it("waits for nothing where there is no message", () => {
        conversation("a", 80, 40).insertAdjacentHTML("afterbegin", `<div class="agent-document"></div>`);
        expect([markIsInView("a"), markIsInView("unknown")]).toEqual([true, true]);
    });
});
