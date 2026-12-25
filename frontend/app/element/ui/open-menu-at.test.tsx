// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * openMenuAt draws the kit Menu for a right-click: the same items as the JS context menu, one menu at a time,
 * downward from the pointer, and focus handed back to what had it.
 */

import { cleanup, fireEvent } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@floating-ui/dom", () => ({
    autoUpdate: vi.fn((_ref: unknown, _el: unknown, update: () => void) => {
        update();
        return vi.fn();
    }),
}));
vi.mock("@/app/platform/pane-overlay", () => ({
    useHiddenTabMarker: () => () => undefined,
    usePaneOverlay: vi.fn(),
}));
vi.mock("@/app/motion/motion", () => ({ shouldReduceMotion: () => true, scaledMs: (ms: number) => ms }));
const computeMenuPosition = vi.hoisted(() => vi.fn(async () => ({ style: { position: "fixed", left: "0px", top: "0px" } })));
vi.mock("@/app/util/menu-position", () => ({ computeMenuPosition }));

import { createSignal } from "solid-js";
import { claimOpen } from "@/app/element/tooltip-timing";
import { closeMenuAt, isMenuAtOpen, onMenuAtOpening } from "@/app/util/menu-at-open";
import { menuEntriesFrom, openMenuAt } from "./open-menu-at";

let frames: FrameRequestCallback[] = [];
const rows = () => [...document.querySelectorAll<HTMLElement>('[role="menu"] > [role^="menuitem"]')];

describe("menuEntriesFrom", () => {
    it("maps a ContextMenuItem list: separators, hidden and disabled rows, checks, icons and picks", () => {
        const click = vi.fn();
        const entries = menuEntriesFrom([
            { label: "Copy", icon: "copy", click },
            { type: "separator" },
            { label: "Hidden", visible: false },
            { label: "Off", enabled: false },
            { label: "Fail over", type: "checkbox", checked: true },
            { label: "Light", type: "radio", checked: false },
        ]);
        expect(entries.map((e) => [e.label, !!e.divider, !!e.disabled, e.type, e.checked, e.icon])).toEqual([
            ["Copy", false, false, undefined, undefined, "copy"],
            ["", true, false, undefined, undefined, undefined],
            ["Off", false, true, undefined, undefined, undefined],
            ["Fail over", false, false, "checkbox", true, undefined],
            ["Light", false, false, "radio", false, undefined],
        ]);
        entries[0].onSelect?.();
        expect(click).toHaveBeenCalledTimes(1);
    });

    it("maps a row of actions, a disabled one and its pick", () => {
        const click = vi.fn();
        const [row] = menuEntriesFrom([{ label: "Split", actions: [{ label: "Split Left", shortcut: "Ctrl+L", click }, { label: "Split Up", enabled: false }] }]);
        expect(row.actions!.map((a) => [a.label, a.shortcut, !!a.disabled])).toEqual([
            ["Split Left", "Ctrl+L", false],
            ["Split Up", undefined, true],
        ]);
        row.actions![0].onSelect?.();
        expect(click).toHaveBeenCalledTimes(1);
    });

    it("leaves no divider at the top or bottom, and never two in a row, once hidden rows are gone", () => {
        const entries = menuEntriesFrom([
            { type: "separator" },
            { label: "Find" },
            { type: "separator" },
            { label: "Hidden", visible: false },
            { type: "separator" },
            { label: "Copy" },
            { type: "separator" },
            { type: "separator" },
            { label: "More" },
            { type: "separator" },
            { label: "Gone", visible: false },
        ]);
        expect(entries.map((e) => (e.divider ? "-" : e.label))).toEqual(["Find", "-", "Copy", "-", "More"]);
        expect(menuEntriesFrom([{ type: "separator" }])).toEqual([]);
    });

    it("carries a description through to the kit row", () => {
        const [row] = menuEntriesFrom([{ label: "Steady", description: "Keep it going." }]);
        expect(row.description).toBe("Keep it going.");
    });

    it("reads `checked` with no type as a choice among peers: a radio that keeps its swatch", () => {
        const [current, other, plain] = menuEntriesFrom([
            { label: "Red", checked: true, swatchColor: "#f00" },
            { label: "Blue", checked: false, swatchColor: "#00f" },
            { label: "Plain" },
        ]);
        expect([current.type, current.checked, current.swatchColor]).toEqual(["radio", true, "#f00"]);
        expect([other.type, other.checked]).toEqual(["radio", false]);
        expect(plain.type).toBeUndefined();
    });

    it("maps a submenu, a swatch and a sublabel, and treats an empty submenu as a plain row", () => {
        const pick = vi.fn();
        const [colour, plain] = menuEntriesFrom([
            { label: "Colour", sublabel: "red", submenu: [{ label: "Red", swatchColor: "#f00", click: pick }, { type: "separator" }, { label: "Blue" }, { type: "separator" }, { label: "Hidden", visible: false }] },
            { label: "Empty", submenu: [] },
        ]);
        expect(colour.sublabel).toBe("red");
        expect(colour.submenu?.map((e) => [e.label, !!e.divider, e.swatchColor])).toEqual([
            ["Red", false, "#f00"],
            ["", true, undefined],
            ["Blue", false, undefined],
        ]);
        colour.submenu![0].onSelect?.();
        expect(pick).toHaveBeenCalledTimes(1);
        expect(plain.submenu).toBeUndefined();
    });
});

describe("openMenuAt", () => {
    beforeEach(() => {
        frames = [];
        computeMenuPosition.mockClear();
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
        vi.stubGlobal("cancelAnimationFrame", () => {});
    });
    afterEach(() => {
        closeMenuAt();
        onMenuAtOpening(null);
        cleanup();
        vi.unstubAllGlobals();
        document.body.innerHTML = "";
    });

    const event = (x = 40, y = 90) => ({ stopPropagation: vi.fn(), clientX: x, clientY: y });

    it("closes the tooltip that is open, so it does not cover the menu", () => {
        const tip = { close: vi.fn() };
        claimOpen(tip);
        openMenuAt([{ label: "Paste" }], event());
        expect(tip.close).toHaveBeenCalled();
    });

    it("leaves the focus to whoever took the keyboard from a web page for it", async () => {
        const giveBack = vi.fn();
        onMenuAtOpening(() => giveBack);
        const behind = document.body.appendChild(document.createElement("input"));
        behind.focus();
        openMenuAt([{ label: "Paste" }], event());
        behind.blur();
        const refocus = vi.spyOn(behind, "focus");
        closeMenuAt();
        await Promise.resolve();
        expect(giveBack.mock.calls).toEqual([[false]]);
        expect(refocus).not.toHaveBeenCalled();
    });

    it("says whether a row's pick closed it, or Escape", () => {
        const giveBack = vi.fn();
        onMenuAtOpening(() => giveBack);
        openMenuAt([{ label: "Paste" }], event());
        fireEvent.click(rows()[0]);
        openMenuAt([{ label: "Paste" }], event());
        fireEvent.keyDown(document.querySelector('[role="menu"]')!, { key: "Escape" });
        expect(giveBack.mock.calls).toEqual([[true], [false]]);
    });

    it("stops the event, shows the rows, and hangs the menu downward from the pointer", () => {
        const ev = event();
        openMenuAt([{ label: "Copy" }, { label: "Copy All" }], ev);
        expect(ev.stopPropagation).toHaveBeenCalled();
        expect(rows().map((r) => r.textContent)).toEqual(["Copy", "Copy All"]);
        for (const cb of frames.splice(0)) cb(0);
        const request = (computeMenuPosition.mock.calls[0] as unknown[])[0] as { anchor: DOMRect; placement: string };
        expect(request.placement).toBe("bottom-start");
        expect([request.anchor.x, request.anchor.y, request.anchor.width]).toEqual([40, 90, 0]);
    });

    it("shows nothing for an empty or all-hidden list", () => {
        openMenuAt([], event());
        openMenuAt([{ label: "x", visible: false }], event());
        expect(document.querySelector('[role="menu"]')).toBeNull();
    });

    it("says whether it is open, for code that must not act while a menu is: open, replaced, closed", () => {
        expect(isMenuAtOpen()).toBe(false);
        openMenuAt([{ label: "First" }], event());
        expect(isMenuAtOpen()).toBe(true);
        openMenuAt([{ label: "Second" }], event());
        expect(isMenuAtOpen()).toBe(true);
        fireEvent.click(rows()[0]);
        expect(isMenuAtOpen()).toBe(false);
    });

    it("closes the menu that is open when another opens", () => {
        openMenuAt([{ label: "First" }], event());
        openMenuAt([{ label: "Second" }], event());
        expect(rows().map((r) => r.textContent)).toEqual(["Second"]);
    });

    it("closes on a pick and runs it; a disabled row does nothing", () => {
        const click = vi.fn();
        const off = vi.fn();
        openMenuAt([{ label: "Off", enabled: false, click: off }, { label: "Copy", click }], event());
        fireEvent.click(rows()[0]);
        expect(off).not.toHaveBeenCalled();
        fireEvent.click(rows()[1]);
        expect(click).toHaveBeenCalledTimes(1);
        expect(document.querySelector('[role="menu"]')).toBeNull();
    });

    it("a keepOpen pick runs and leaves the menu open, and the checked row follows it", () => {
        const [picked, setPicked] = createSignal("red");
        const colour = (id: string): ContextMenuItem => ({
            label: id,
            swatchColor: id,
            checked: picked() === id,
            live: () => ({ checked: picked() === id }),
            keepOpen: true,
            click: () => setPicked(id),
        });
        openMenuAt([colour("red"), colour("blue"), { label: "Close", click: () => {} }], event());
        const checked = () => rows().map((r) => r.getAttribute("aria-checked"));
        expect(checked()).toEqual(["true", "false", null]);
        fireEvent.click(rows()[1]);
        expect(picked()).toBe("blue");
        expect(rows()).toHaveLength(3);
        expect(checked()).toEqual(["false", "true", null]);
        fireEvent.click(rows()[0]);
        expect(checked()).toEqual(["true", "false", null]);
        // A row without keepOpen still closes it.
        fireEvent.click(rows()[2]);
        expect(document.querySelector('[role="menu"]')).toBeNull();
    });

    it("a keepOpen row from the keyboard: Enter applies it and the menu stays", () => {
        const click = vi.fn();
        openMenuAt([{ label: "Red", keepOpen: true, click }, { label: "Blue", keepOpen: true, click }], event());
        const menu = document.querySelector<HTMLElement>('[role="menu"]')!;
        fireEvent.keyDown(menu, { key: "ArrowDown" });
        fireEvent.keyDown(menu, { key: "Enter" });
        fireEvent.keyDown(menu, { key: "ArrowDown" });
        fireEvent.keyDown(menu, { key: " " });
        expect(click).toHaveBeenCalledTimes(2);
        expect(document.querySelector('[role="menu"]')).not.toBeNull();
    });

    it("closes on an outside press and on Esc", () => {
        openMenuAt([{ label: "Copy" }], event());
        fireEvent.mouseDown(document.body);
        expect(document.querySelector('[role="menu"]')).toBeNull();
        openMenuAt([{ label: "Copy" }], event());
        fireEvent.keyDown(window, { key: "Escape" });
        expect(document.querySelector('[role="menu"]')).toBeNull();
    });

    it("gives focus back to what had it when the menu closes without a pick", async () => {
        const field = document.createElement("input");
        document.body.appendChild(field);
        field.focus();
        openMenuAt([{ label: "Copy" }], event());
        (document.querySelector('[role="menu"]') as HTMLElement).focus();
        fireEvent.mouseDown(document.body);
        (document.activeElement as HTMLElement | null)?.blur();
        await Promise.resolve();
        expect(document.activeElement).toBe(field);
    });

    it("leaves focus where a pick moved it", async () => {
        const field = document.createElement("input");
        const other = document.createElement("input");
        document.body.append(field, other);
        field.focus();
        openMenuAt([{ label: "Go", click: () => other.focus() }], event());
        fireEvent.click(rows()[0]);
        await Promise.resolve();
        expect(document.activeElement).toBe(other);
    });
});
