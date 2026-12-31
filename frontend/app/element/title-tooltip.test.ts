// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@floating-ui/dom", () => ({
    autoUpdate: vi.fn(() => vi.fn()),
    computePosition: vi.fn(() => Promise.resolve({ x: 7, y: 9 })),
    flip: vi.fn(() => ({})),
    offset: vi.fn(() => ({})),
    shift: vi.fn(() => ({})),
}));

import { autoUpdate, computePosition, type VirtualElement } from "@floating-ui/dom";
import { giveTitleBack, initTitleTooltips, takeTitle, tipTarget } from "./title-tooltip";
import { beginDrag, endDrag } from "@/app/drag/drag-session";
import { claimOpen, closeOpenTips, forgetOpen, isWarm, resetTooltipTiming } from "./tooltip-timing";
import { setOpenMenuAt } from "@/app/util/menu-at-open";

let stop: () => void;
beforeEach(() => {
    vi.useFakeTimers();
    stop = initTitleTooltips(document);
    // Whatever an earlier test left open or just closed no longer counts as warm.
    resetTooltipTiming();
});
afterEach(() => {
    stop();
    vi.useRealTimers();
    document.body.innerHTML = "";
});

const panel = () => document.body.querySelector<HTMLElement>("[data-pane-overlay]");
/** The panel itself: the body inside the shell that is placed, which carries the chrome zoom and the fade. */
const body = () => panel()!.firstElementChild as HTMLElement;
const over = (el: Element) => el.dispatchEvent(new Event("pointerover", { bubbles: true }));
const settle = (ms: number) => vi.advanceTimersByTimeAsync(ms);

function add(html: string): HTMLElement {
    const host = document.body.appendChild(document.createElement("div"));
    host.innerHTML = html;
    return host.firstElementChild as HTMLElement;
}

describe("takeTitle", () => {
    it("moves the title to data-title-tip and labels an element that has no text of its own", () => {
        const el = add('<button title="Close"><i></i></button>');
        expect(takeTitle(el)).toBe("Close");
        expect(el.getAttribute("title")).toBe("");
        expect(el.dataset.titleTip).toBe("Close");
        expect(el.getAttribute("aria-label")).toBe("Close");
    });

    it("describes an element that has text, and leaves an aria-label of its own alone", () => {
        const withText = add('<button title="Close this tab">Close</button>');
        takeTitle(withText);
        expect(withText.hasAttribute("aria-label")).toBe(false);
        expect(withText.getAttribute("aria-description")).toBe("Close this tab");

        const labelled = add('<button aria-label="Mine" title="Longer"><i></i></button>');
        takeTitle(labelled);
        expect(labelled.getAttribute("aria-label")).toBe("Mine");
    });

    it("replaces the label it set earlier when the title changes, and drops it when the application removes the title", () => {
        const el = add('<button title="One"><i></i></button>');
        takeTitle(el);
        el.setAttribute("title", "Two");
        expect(takeTitle(el)).toBe("Two");
        expect(el.getAttribute("aria-label")).toBe("Two");
        el.removeAttribute("title");
        expect(takeTitle(el)).toBe("");
        expect(el.dataset.titleTip).toBeUndefined();
        expect(el.hasAttribute("aria-label")).toBe(false);
        giveTitleBack(el);
        expect(el.hasAttribute("title")).toBe(false);
    });
});

describe("giveTitleBack", () => {
    it("puts the title back and removes the label it made", () => {
        const el = add('<button title="Close"><i></i></button>');
        takeTitle(el);
        giveTitleBack(el);
        expect(el.getAttribute("title")).toBe("Close");
        expect(el.hasAttribute("aria-label")).toBe(false);
        expect(el.hasAttribute("data-title-tip-aria")).toBe(false);
        expect(el.dataset.titleTip).toBeUndefined();
    });

    it("leaves a label of the element's own, and a title the application set meanwhile", () => {
        const el = add('<button aria-label="Mine" title="Close"><i></i></button>');
        takeTitle(el);
        el.setAttribute("title", "Newer");
        giveTitleBack(el);
        expect(el.getAttribute("aria-label")).toBe("Mine");
        expect(el.getAttribute("title")).toBe("Newer");
    });
});

describe("the delegated tooltip", () => {
    it("gives the title back when the pointer has left, so a title the application removes later shows nothing", async () => {
        const el = add('<button title="Cancel sign-in">x</button>');
        const plain = add('<span class="plain">y</span>');
        over(el);
        await settle(100);
        over(plain);
        await settle(150);
        expect(panel()).toBeNull();
        expect(el.getAttribute("title")).toBe("Cancel sign-in");
        // The application clears it (a reactive label that is no longer set).
        el.removeAttribute("title");
        over(el);
        await settle(150);
        expect(panel()).toBeNull();
    });

    it("draws a title, a blank line and an explanation as two parts, and a plain title as one text", async () => {
        const el = add('<button title="Pin to window&#10;&#10;Keep this pane on screen">x</button>');
        const plain = add('<button title="Close">y</button>');
        over(el);
        await settle(100);
        expect(body().querySelector(".tip-title")?.textContent).toBe("Pin to window");
        expect(body().querySelector(".tip-body")?.textContent).toBe("Keep this pane on screen");
        // The accessible label keeps the whole text.
        expect(el.getAttribute("aria-description")).toBe("Pin to window\n\nKeep this pane on screen");
        over(plain);
        await settle(100);
        expect(body().querySelector(".tip-title")).toBeNull();
        expect(body().textContent).toBe("Close");
    });

    it("closes when the application removes the title while the pointer is on it, and does not bring it back", async () => {
        const el = add('<button title="Cancel sign-in">x</button>');
        const plain = add('<span class="plain">y</span>');
        over(el);
        await settle(100);
        expect(panel()!.textContent).toBe("Cancel sign-in");
        el.removeAttribute("title");
        over(el);
        expect(panel()).toBeNull();
        over(plain);
        await settle(150);
        expect(el.hasAttribute("title")).toBe(false);
        over(el);
        await settle(150);
        expect(panel()).toBeNull();
    });

    it("closes an immediate tooltip that is open around it, as a tab with a summary around its close button", async () => {
        const close = vi.fn();
        const summary = { close };
        claimOpen(summary, false);
        // The summary tooltip is not what makes the next one warm.
        expect(isWarm()).toBe(false);
        const el = add('<button title="Close tab">x</button>');
        over(el);
        expect(close).toHaveBeenCalledTimes(1);
        forgetOpen(summary);
    });

    it("after a click the tooltip is gone but the title stays taken until the pointer leaves the element", async () => {
        const el = add('<button title="Save"><i class="icon"></i></button>');
        const plain = add('<span class="plain">y</span>');
        over(el);
        await settle(100);
        expect(panel()).not.toBeNull();
        el.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        expect(panel()).toBeNull();
        expect(el.getAttribute("title")).toBe("");
        // Moving inside it does not bring the tooltip back, or the native title.
        over(el.querySelector(".icon")!);
        await settle(150);
        expect(panel()).toBeNull();
        expect(el.getAttribute("title")).toBe("");
        over(plain);
        expect(el.getAttribute("title")).toBe("Save");
        over(el);
        await settle(100);
        expect(panel()!.textContent).toBe("Save");
    });

    it("stays quiet on a titled element that the click put under the resting pointer, until the pointer leaves it", async () => {
        const at = { clientX: 100, clientY: 20, bubbles: true };
        const el = add('<button title="Start"><i></i></button>');
        const plain = add('<span class="plain">y</span>');
        el.dispatchEvent(new PointerEvent("pointerover", at));
        await settle(100);
        expect(panel()!.textContent).toBe("Start");
        el.dispatchEvent(new PointerEvent("pointerdown", at));
        window.dispatchEvent(new PointerEvent("pointerup", at));
        // The click replaces the control, and the browser reports the new one as entered at the same point.
        el.remove();
        const next = add('<button title="Stop"><i></i></button>');
        next.dispatchEvent(new PointerEvent("pointerover", { ...at, clientX: 102 }));
        await settle(150);
        expect(panel()).toBeNull();
        // Its title is taken, so the browser's own tooltip does not show in its place.
        expect(next.getAttribute("title")).toBe("");

        plain.dispatchEvent(new PointerEvent("pointerover", { clientX: 300, clientY: 200, bubbles: true }));
        window.dispatchEvent(new PointerEvent("pointermove", { clientX: 300, clientY: 200 }));
        expect(next.getAttribute("title")).toBe("Stop");
        next.dispatchEvent(new PointerEvent("pointerover", at));
        await settle(100);
        expect(panel()!.textContent).toBe("Stop");
    });

    it("keeps showing while the pointer moves inside an element whose title it took", async () => {
        const el = add('<button title="Save"><i class="icon"></i></button>');
        over(el);
        await settle(100);
        over(el.querySelector(".icon")!);
        await settle(150);
        expect(panel()!.textContent).toBe("Save");
    });

    it("shows the shared tooltip after the short rest, instead of the native one", async () => {
        const el = add('<button title="Save"><i></i></button>');
        over(el);
        expect(el.getAttribute("title")).toBe("");
        await settle(20);
        expect(panel()!.textContent).toBe("Save");
        expect(body().style.opacity).toBe("0");
        await settle(60);
        expect(body().style.opacity).toBe("1");
        expect(panel()!.style.left).toBe("7px");
        expect(body().getAttribute("role")).toBe("tooltip");
    });

    it("is drawn in the shared tooltip panel, whose width rule it does not override", async () => {
        const el = add('<button title="Save"><i></i></button>');
        over(el);
        await settle(80);
        expect(body().classList.contains("tip-panel")).toBe(true);
        expect(body().style.maxWidth).toBe("");
        expect(body().style.whiteSpace).toBe("");
    });

    it("uses the nearest titled ancestor when the pointer is over a child", async () => {
        const el = add('<button title="Save"><i class="child"></i></button>');
        over(el.querySelector(".child")!);
        await settle(100);
        expect(panel()!.textContent).toBe("Save");
    });

    it("goes after a short grace when the pointer moves to something without a title", async () => {
        const el = add('<div><button title="Save">x</button><span class="plain">y</span></div>').querySelector("button")!;
        over(el);
        await settle(100);
        over(document.querySelector(".plain")!);
        await settle(50);
        expect(panel()).not.toBeNull();
        await settle(100);
        expect(panel()).toBeNull();
    });

    it("moves to the next titled element at once, from a cold start", async () => {
        const host = add('<div><button title="One">1</button><button title="Two">2</button></div>');
        const [one, two] = [...host.querySelectorAll("button")];
        over(one);
        await settle(20);
        // The first one is still within its 40 ms rest: a cold start waits.
        expect(body().style.opacity).toBe("0");
        await settle(100);
        over(two);
        await settle(20);
        expect(document.body.querySelectorAll("[data-pane-overlay]")).toHaveLength(1);
        expect(panel()!.textContent).toBe("Two");
        expect(body().style.opacity).toBe("1");
    });

    it("closes when something is pressed", async () => {
        const el = add('<button title="Save">x</button>');
        over(el);
        await settle(100);
        el.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        expect(panel()).toBeNull();
    });

    it("leaves option, iframe and data-native-title elements to the browser", async () => {
        const host = add(
            '<div><select><option title="Native">a</option></select><iframe title="Frame"></iframe><span data-native-title title="Mine">z</span></div>'
        );
        for (const el of host.querySelectorAll("option, iframe, span")) {
            over(el);
            await settle(100);
            expect(el.getAttribute("title")).not.toBeNull();
            expect(panel()).toBeNull();
        }
    });

    it("leaves an element that has its own data-tip tooltip alone", async () => {
        const el = add('<span data-tip="Mine">x</span>');
        over(el);
        await settle(100);
        expect(panel()).toBeNull();
    });

    it("shows nothing for an empty title", async () => {
        const el = add('<button title="">x</button>');
        over(el);
        await settle(100);
        expect(panel()).toBeNull();
    });

    it("does not start while the primary button is held, but takes the title later", async () => {
        const pointer = await import("@/app/util/pointer-drag-state");
        const spy = vi.spyOn(pointer, "isPrimaryButtonDown").mockReturnValue(true);
        const el = add('<button title="Save">x</button>');
        over(el);
        await settle(100);
        expect(panel()).toBeNull();
        spy.mockReturnValue(false);
        over(el);
        await settle(100);
        expect(panel()!.textContent).toBe("Save");
        spy.mockRestore();
    });

    it("shows again after a press whose release went to a native select's list", async () => {
        const select = add("<select><option>one</option><option>two</option></select>");
        const el = add('<button title="Save">x</button>');
        // The press opens the list, a window of its own, which takes the release: no pointerup, no blur.
        select.dispatchEvent(new PointerEvent("pointerdown", { button: 0, buttons: 1, pointerType: "mouse", clientX: 10, clientY: 10, bubbles: true }));
        el.dispatchEvent(new PointerEvent("pointerover", { buttons: 0, pointerType: "mouse", clientX: 200, clientY: 90, bubbles: true }));
        await settle(100);
        expect(panel()!.textContent).toBe("Save");
    });

    it("stops listening, and removes its panel, when stopped", async () => {
        const el = add('<button title="Save">x</button>');
        over(el);
        await settle(100);
        stop();
        expect(panel()).toBeNull();
        over(el);
        await settle(100);
        expect(panel()).toBeNull();
        stop = initTitleTooltips(document);
    });
});

describe("an instant tip (tip(text, { instant: true }))", () => {
    const INSTANT = '<button data-hover-tip="Folds it" data-hover-tip-instant="" aria-description="Folds it">Collapsed</button>';
    /** jsdom has no focus ring to ask: say the element is shown focused by the keyboard, or not. */
    const keyboardFocus = (el: HTMLElement, fromKeyboard: boolean) => {
        const matches = el.matches.bind(el);
        el.matches = ((sel: string) => (sel === ":focus-visible" ? fromKeyboard : matches(sel))) as typeof el.matches;
        el.dispatchEvent(new Event("focusin", { bubbles: true }));
    };

    it("shows the moment the pointer is on the element, with none of the short rest", async () => {
        const el = add(INSTANT);
        over(el);
        await settle(0);
        expect(panel()!.textContent).toBe("Folds it");
        expect(body().style.opacity).toBe("1");
    });

    it("an ordinary tip still waits the short rest on a cold start", async () => {
        const el = add('<button data-hover-tip="Plain">x</button>');
        over(el);
        await settle(0);
        expect(body().style.opacity).toBe("0");
    });

    it("shows when the keyboard focuses the element, and goes when focus leaves", async () => {
        const el = add(INSTANT);
        keyboardFocus(el, true);
        await settle(20);
        expect(panel()!.textContent).toBe("Folds it");
        expect(body().style.opacity).toBe("1");
        el.dispatchEvent(new Event("focusout", { bubbles: true }));
        expect(panel()).toBeNull();
    });

    it("keyboard focus measures nothing in its own task: the first placement waits for the next frame", async () => {
        const el = add(INSTANT);
        vi.mocked(autoUpdate).mockClear();
        vi.mocked(computePosition).mockClear();
        keyboardFocus(el, true);
        expect(panel()).not.toBeNull();
        expect(vi.mocked(autoUpdate)).not.toHaveBeenCalled();
        expect(vi.mocked(computePosition)).not.toHaveBeenCalled();
        await settle(20);
        expect(vi.mocked(autoUpdate)).toHaveBeenCalledTimes(1);
        expect(vi.mocked(computePosition)).toHaveBeenCalled();
    });

    it("an element taken off the page takes its tip with it, when the tip is next placed", async () => {
        const el = add(INSTANT);
        vi.mocked(autoUpdate).mockClear();
        over(el);
        await settle(20);
        expect(panel()).not.toBeNull();
        const replace = vi.mocked(autoUpdate).mock.calls.at(-1)![2] as () => void;
        el.remove();
        replace();
        await settle(20);
        expect(panel()).toBeNull();
    });

    it("focus that leaves before the frame cancels the placement", async () => {
        const el = add(INSTANT);
        vi.mocked(autoUpdate).mockClear();
        keyboardFocus(el, true);
        el.dispatchEvent(new Event("focusout", { bubbles: true }));
        await settle(20);
        expect(vi.mocked(autoUpdate)).not.toHaveBeenCalled();
        expect(panel()).toBeNull();
    });

    it("a pointer opening still places in its own task", async () => {
        const el = add(INSTANT);
        vi.mocked(autoUpdate).mockClear();
        over(el);
        expect(vi.mocked(autoUpdate)).toHaveBeenCalledTimes(1);
    });

    it("moves along a row with the arrow keys: a key press closes it and the next focus shows the next at once", async () => {
        const host = add('<div><button data-hover-tip="One" data-hover-tip-instant="">1</button><button data-hover-tip="Two" data-hover-tip-instant="">2</button></div>');
        const [a, b] = Array.from(host.querySelectorAll<HTMLElement>("button"));
        keyboardFocus(a, true);
        await settle(0);
        expect(panel()!.textContent).toBe("One");
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
        a.dispatchEvent(new Event("focusout", { bubbles: true }));
        keyboardFocus(b, true);
        await settle(20);
        expect(panel()!.textContent).toBe("Two");
        expect(body().style.opacity).toBe("1");
    });

    it("does not show for a click's focus, nor for an element without an instant tip", async () => {
        const clicked = add(INSTANT);
        keyboardFocus(clicked, false);
        await settle(100);
        expect(panel()).toBeNull();
        const plain = add('<button data-hover-tip="Plain">x</button>');
        keyboardFocus(plain, true);
        await settle(100);
        expect(panel()).toBeNull();
    });
});

describe("data-hover-tip (tip.ts)", () => {
    it("shows the shared tooltip for an element with data-hover-tip, leaving its attributes alone", async () => {
        const el = add('<span data-hover-tip="Full name" aria-description="Full name">Fu…</span>');
        over(el);
        await settle(100);
        expect(panel()!.textContent).toBe("Full name");
        expect(el.hasAttribute("title")).toBe(false);
        expect(el.hasAttribute("aria-label")).toBe(false);
        expect(el.getAttribute("aria-description")).toBe("Full name");
        expect(el.getAttribute("data-hover-tip")).toBe("Full name");
    });

    it("shows it when the pointer is on a child, and follows a label that changes while it is open", async () => {
        const el = add('<div data-hover-tip="One"><b class="inner">x</b></div>');
        over(el.querySelector(".inner")!);
        await settle(100);
        expect(panel()!.textContent).toBe("One");
        el.setAttribute("data-hover-tip", "Two");
        over(el);
        expect(panel()!.textContent).toBe("Two");
        el.removeAttribute("data-hover-tip");
        over(el);
        expect(panel()).toBeNull();
    });

    it("follows a label that changes under a still pointer, with no pointer event", async () => {
        const el = add('<div data-hover-tip="Step one">x</div>');
        over(el);
        await settle(100);
        expect(panel()!.textContent).toBe("Step one");
        el.setAttribute("data-hover-tip", "Step two");
        await settle(0);
        expect(panel()!.textContent).toBe("Step two");
        el.setAttribute("data-hover-tip", "Step three");
        el.setAttribute("data-hover-tip", "Step four");
        await settle(0);
        expect(panel()!.textContent).toBe("Step four");
        el.removeAttribute("data-hover-tip");
        await settle(0);
        expect(panel()).toBeNull();
    });

    it("follows a title that the application changes under a still pointer, and keeps it taken", async () => {
        const el = add('<button title="Sending">x</button>');
        over(el);
        await settle(100);
        expect(panel()!.textContent).toBe("Sending");
        el.setAttribute("title", "Sent");
        await settle(0);
        expect(panel()!.textContent).toBe("Sent");
        expect(el.getAttribute("title")).toBe("");
        expect(el.dataset.titleTip).toBe("Sent");
        expect(el.getAttribute("aria-description")).toBe("Sent");
        el.removeAttribute("title");
        await settle(0);
        expect(panel()).toBeNull();
    });

    it("stops watching once it has closed, and watches the next element it opens for", async () => {
        const first = add('<div data-hover-tip="First">x</div>');
        const second = add('<div data-hover-tip="Second">y</div>');
        over(first);
        await settle(100);
        over(second);
        await settle(100);
        expect(panel()!.textContent).toBe("Second");
        first.setAttribute("data-hover-tip", "First changed");
        await settle(0);
        expect(panel()!.textContent).toBe("Second");
        second.setAttribute("data-hover-tip", "Second changed");
        await settle(0);
        expect(panel()!.textContent).toBe("Second changed");
        document.dispatchEvent(new Event("pointerdown"));
        expect(panel()).toBeNull();
        second.setAttribute("data-hover-tip", "Second again");
        await settle(0);
        expect(panel()).toBeNull();
    });

    it("closes when the pointer moves to an element with no label, and an empty tip shows nothing", async () => {
        const el = add('<span data-hover-tip="Name">x</span>');
        const empty = add('<span data-hover-tip="">y</span>');
        const plain = add('<span>z</span>');
        over(el);
        await settle(100);
        expect(panel()).not.toBeNull();
        over(plain);
        await settle(150);
        expect(panel()).toBeNull();
        over(empty);
        await settle(150);
        expect(panel()).toBeNull();
    });
});

describe("where a tip goes (tipTarget)", () => {
    const rect = (el: Element, r: { left: number; top: number; width: number; height: number }) =>
        vi.spyOn(el, "getBoundingClientRect").mockReturnValue(new DOMRect(r.left, r.top, r.width, r.height));

    it("is above the element, unless it is in a panel that asks for its tips beside it", () => {
        const el = add('<span data-hover-tip="Name">x</span>');
        expect(tipTarget(el)).toEqual({ reference: el, placement: "top" });
    });

    it("is beside the panel, level with the element: the panel's width and the element's height", () => {
        const host = add('<div data-hover-tip-beside><div><button data-hover-tip="Folds it">x</button></div></div>');
        const button = host.querySelector("button")!;
        rect(host, { left: 300, top: 100, width: 200, height: 260 });
        rect(button, { left: 330, top: 220, width: 60, height: 24 });
        const { reference, placement } = tipTarget(button);
        expect(placement).toBe("left");
        const box = reference.getBoundingClientRect();
        expect([box.left, box.right, box.top, box.bottom]).toEqual([300, 500, 220, 244]);
    });

    it("is placed from that reference when the tooltip opens, and follows the control as it moves", async () => {
        const host = add('<div data-hover-tip-beside><button data-hover-tip="Folds it" data-hover-tip-instant>x</button></div>');
        const button = host.querySelector("button")!;
        rect(host, { left: 300, top: 100, width: 200, height: 260 });
        rect(button, { left: 330, top: 220, width: 60, height: 24 });
        vi.mocked(computePosition).mockClear();
        over(button);
        await settle(0);
        const [reference, , options] = vi.mocked(computePosition).mock.calls[0] as unknown as [VirtualElement, unknown, { placement: string }];
        expect(options.placement).toBe("left");
        expect(reference.getBoundingClientRect().left).toBe(300);
        expect(reference.contextElement).toBe(button);
    });
});

describe("the delegated tooltip in the drag mode of a pane or a tab", () => {
    afterEach(() => endDrag("cancel"));

    it("opens nothing while a pane or a tab is dragged, and leaves the element's title where it was", async () => {
        const el = add('<button title="Cancel sign-in">x</button>');
        beginDrag("pane-tab");
        over(el);
        await settle(200);
        expect(panel()).toBeNull();
        expect(el.getAttribute("title")).toBe("Cancel sign-in");
    });

    it("closes the open tip when a drag starts and gives the title back", async () => {
        const el = add('<button title="Cancel sign-in">x</button>');
        over(el);
        await settle(200);
        expect(panel()).not.toBeNull();
        beginDrag("tile");
        expect(panel()).toBeNull();
        expect(el.getAttribute("title")).toBe("Cancel sign-in");
    });

    // The press closes the handle's tip and the drag takes the pointer away. When the drag ends the browser still
    // reports the handle as entered, from where the pointer was, and no leave follows.
    it("keeps the dragged handle's tip away until the pointer has left the handle and come back", async () => {
        const handle = add('<div data-hover-tip="Drag to move this pane">x</div>');
        const other = add("<div>pane body</div>");
        over(handle);
        await settle(200);
        handle.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        const drag = beginDrag("tile");
        endDrag("drop", drag.dragId);
        over(handle);
        await settle(200);
        expect(panel()).toBeNull();
        over(other);
        over(handle);
        await settle(200);
        expect(panel()).not.toBeNull();
    });

    it("shows a tip again for a hover after the drag has ended", async () => {
        const el = add('<button title="Cancel sign-in">x</button>');
        const drag = beginDrag("window-tab");
        endDrag("drop", drag.dragId);
        over(el);
        await settle(200);
        expect(panel()).not.toBeNull();
    });
});

describe("with a pane's menu open", () => {
    afterEach(() => setOpenMenuAt(null));

    it("takes the open tip down and keeps it away while the pointer rests", async () => {
        const el = add('<button title="Path">x</button>');
        over(el);
        await settle(200);
        expect(panel()).not.toBeNull();
        setOpenMenuAt(() => {});
        closeOpenTips();
        over(el);
        await settle(200);
        expect(panel()).toBeNull();
        expect(el.getAttribute("title")).toBe("");
    });

    it("shows none outside the menu, and the menu's own", async () => {
        const outside = add('<button title="Path">x</button>');
        const menu = add('<div role="menu"><button title="Split Left">y</button></div>');
        setOpenMenuAt(() => {});
        over(outside);
        await settle(200);
        expect(panel()).toBeNull();
        over(menu.firstElementChild!);
        await settle(200);
        expect(panel()).not.toBeNull();
    });
});
