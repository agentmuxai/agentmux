// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for the window tab strip's <Tab> — specifically the close-button
 * click-containment contract from
 * docs/specs/SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH_2026_08_25.md §§2-3: a click
 * on the "✕" must fire onClose ONLY, never bubble to the tab's own
 * onClick={onSelect}. The bubbled select is what raced SetActiveTab against
 * CloseTab on the backend and produced the select/deselect flash.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

const keys = vi.hoisted(() => ({ reclaim: vi.fn(() => Promise.resolve()) }));
vi.mock("@/app/store/global", () => ({
    atoms: {},
    refocusNode: vi.fn(),
    getApi: () => ({ reclaimWindowFocus: keys.reclaim }),
}));
// The tab refocuses the pane 10 ms after a rename ends: with no layout in a test, that must not run.
vi.mock("@/app/store/block-component-registry", () => ({ refocusNode: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/services", () => ({
    ObjectService: {
        UpdateTabName: vi.fn(() => Promise.resolve()),
        UpdateObjectMeta: vi.fn(() => Promise.resolve()),
    },
}));
// Pane colours read the window's theme; this window has the default one.
vi.mock("@/app/store/window-appearance", () => ({ currentWindowTheme: () => "default", settledWindowTheme: () => "default" }));
vi.mock("@/app/store/mos", () => ({
    makeORef: (otype: string, oid: string) => `${otype}:${oid}`,
    useMuxObjectValue: () => [
        () => ({ otype: "tab", oid: "tab-1", version: 1, name: "Tab One", meta: {}, blockids: ["blk-1"] }),
        () => false,
    ],
}));
vi.mock("@/app/tab/tab-measure", () => ({ measureTabWidth: () => 100 }));

import { emitActivityFlash, type FlashTarget, patternDurationMs } from "@/app/notification/activity-flash";
import { ObjectService } from "@/app/store/services";
import { Tab } from "./tab";

// A two-strike syllable, 74 ms apart, landing 30 ms from now.
const flashFrom = (blockId: string): FlashTarget => ({
    blockId,
    pattern: {
        strikes: [
            { atMs: 0, intensity: 0.5 },
            { atMs: 74, intensity: 0.5 },
        ],
    },
    delayMs: 30,
});

afterEach(() => cleanup());

function renderTab(
    overrides: { onSelect?: () => void; onClose?: (e: MouseEvent | null) => void; active?: boolean } = {}
) {
    const onSelect = overrides.onSelect ?? vi.fn();
    const onClose = overrides.onClose ?? vi.fn();
    const utils = render(() => (
        <Tab
            id="tab-1"
            active={overrides.active ?? false}
            isFirst={false}
            isBeforeActive={false}
            isDragging={false}
            tabWidth={0}
            isNew={false}
            onSelect={onSelect}
            onClose={onClose}
            onDragStart={vi.fn()}
            onLoaded={vi.fn()}
        />
    ));
    return { ...utils, onSelect, onClose };
}

describe("Tab close button", () => {
    it("fires onClose and never onSelect when the close button of a background tab is clicked", async () => {
        const { container, onSelect, onClose } = renderTab();
        const closeButton = container.querySelector<HTMLButtonElement>("button[aria-label='Close tab']");
        expect(closeButton).not.toBeNull();

        await userEvent.click(closeButton!);

        expect(onClose).toHaveBeenCalledTimes(1);
        expect(onSelect).not.toHaveBeenCalled();
    });

    it("still fires onSelect for a click on the tab body itself", async () => {
        const { container, onSelect, onClose } = renderTab();
        const tabEl = container.querySelector<HTMLDivElement>(".tab");
        expect(tabEl).not.toBeNull();

        await userEvent.click(tabEl!.querySelector(".name")!);

        expect(onSelect).toHaveBeenCalledTimes(1);
        expect(onClose).not.toHaveBeenCalled();
    });
});

// The tab's right-click panel: Font Awesome icons in place of the old emoji glyphs
// (SPEC_CONTEXT_MENU_ICONS_2026_10_25.md §3).
describe("Tab context panel", () => {
    it("draws Rename and Close menu with Font Awesome icons, not emoji", async () => {
        const { container } = renderTab();
        fireEvent.contextMenu(container.querySelector(".tab")!);
        const buttons = [...document.querySelectorAll<HTMLButtonElement>(".tab-context-btn, .tab-context-btn-close")];
        expect(buttons.map((b) => b.textContent?.trim())).toEqual(["Rename", "Close menu"]);
        expect(buttons[0].querySelector("i.fa-pen")).not.toBeNull();
        expect(buttons[1].querySelector("i.fa-xmark")).not.toBeNull();
    });

    it("stays open when a colour is picked, so colours can be tried one after another; Close menu closes it", async () => {
        const { container } = renderTab();
        fireEvent.contextMenu(container.querySelector(".tab")!);
        const swatch = document.querySelector<HTMLElement>(".tab-context-panel [role='radio'], .tab-context-panel .palette-swatch, .tab-context-panel button[aria-label]");
        expect(swatch).not.toBeNull();
        fireEvent.click(swatch!);
        expect(document.querySelector(".tab-context-panel")).not.toBeNull();
        fireEvent.click(document.querySelector<HTMLButtonElement>(".tab-context-btn-close")!);
        expect(document.querySelector(".tab-context-panel")).toBeNull();
    });
});

// SPEC_AGENT_ACTIVITY_TAB_FLASH_2026_09_23.md — a tab clicks, subtly, on
// every tone from one of ITS panes, active or not. Its fill is a tint of its
// own color (tab.scss), never the pane's, so no base color is set.
describe("Tab activity flash", () => {
    function stubAnimate() {
        const animate = vi.fn((..._args: unknown[]) => ({ cancel: vi.fn() }) as unknown as Animation);
        const original = HTMLElement.prototype.animate;
        HTMLElement.prototype.animate = animate as unknown as typeof HTMLElement.prototype.animate;
        return { animate, restore: () => (HTMLElement.prototype.animate = original) };
    }

    it("clicks the tab's overlay for a block in this tab, without a pane color", () => {
        const { animate, restore } = stubAnimate();
        const { container } = renderTab();
        emitActivityFlash(flashFrom("blk-1"));
        const inner = container.querySelector<HTMLDivElement>(".tab-inner")!;
        expect(animate).toHaveBeenCalledTimes(1);
        expect(animate.mock.instances[0]).toBe(inner);
        expect(animate.mock.calls[0][1]).toMatchObject({ pseudoElement: "::before" });
        // The sound's own pattern and delay reach the animation.
        const { pattern, delayMs } = flashFrom("blk-1");
        expect((animate.mock.calls[0][1] as KeyframeAnimationOptions).duration).toBeCloseTo(
            delayMs + patternDurationMs(pattern),
            5
        );
        expect(inner.style.getPropertyValue("--activity-flash-base")).toBe("");
        restore();
    });

    it("the active tab clicks too", () => {
        const { animate, restore } = stubAnimate();
        renderTab({ active: true });
        emitActivityFlash(flashFrom("blk-1"));
        expect(animate).toHaveBeenCalledTimes(1);
        restore();
    });

    it("ignores a block that lives in another tab", () => {
        const { animate, restore } = stubAnimate();
        renderTab();
        emitActivityFlash(flashFrom("blk-elsewhere"));
        expect(animate).not.toHaveBeenCalled();
        restore();
    });

    it("unsubscribes on unmount", () => {
        const { animate, restore } = stubAnimate();
        const { unmount } = renderTab();
        unmount();
        emitActivityFlash(flashFrom("blk-1"));
        expect(animate).not.toHaveBeenCalled();
        restore();
    });
});

describe("window tab colour tones", () => {
    it("draws a picked colour as the pane-tab pill tones, not the solid swatch", async () => {
        const { windowTabToneVars } = await import("./tab");
        const { PALETTE } = await import("@/app/theme/palette");
        for (const light of [false, true]) {
            for (const { hex } of PALETTE) {
                const tone = windowTabToneVars(hex, light)!;
                expect(tone["--tab-bg"]).not.toBe(hex);
                expect(tone["--tab-bg-active"]).not.toBe(tone["--tab-bg"]);
                expect(tone["--tab-underline"]).toMatch(/^#[0-9a-f]{6}$/);
            }
        }
    });

    it("keeps the theme's text readable on the pill in both themes", async () => {
        const { windowTabToneVars } = await import("./tab");
        const { PALETTE } = await import("@/app/theme/palette");
        const { contrastRatio } = await import("@/app/block/pane-color-scheme");
        // Representative theme text: near-white on dark, near-black on light.
        for (const { light, text } of [
            { light: false, text: "#f0f0f0" },
            { light: true, text: "#1a1a1a" },
        ]) {
            for (const { hex } of PALETTE) {
                const tone = windowTabToneVars(hex, light)!;
                expect(contrastRatio(text, tone["--tab-bg"])).toBeGreaterThanOrEqual(4.5);
                expect(contrastRatio(text, tone["--tab-bg-active"])).toBeGreaterThanOrEqual(4.5);
            }
        }
    });

    it("returns nothing for a value that is not a hex colour", async () => {
        const { windowTabToneVars } = await import("./tab");
        expect(windowTabToneVars("not-a-colour", false)).toBeUndefined();
    });
});


// One way to rename: a double-click, the context panel and the shortcut all start it the same way, and the keyboard is
// taken back from a browser pane first (a tab with a browser pane dragged into it could not be renamed).
describe("renaming a tab", () => {
    const nameOf = (container: HTMLElement) => container.querySelector<HTMLDivElement>(".name")!;
    const settle = () => new Promise((r) => setTimeout(r, 5));

    it("the name has the caret before the host answers, so a menu closing over a page hands nothing back", async () => {
        keys.reclaim.mockReturnValueOnce(new Promise<void>(() => {}));
        const { container } = renderTab();
        fireEvent.dblClick(nameOf(container));
        await settle();
        expect(document.activeElement).toBe(nameOf(container));
    });

    it("a double-click takes the keyboard back and opens the name for editing", async () => {
        keys.reclaim.mockClear();
        const { container } = renderTab();
        fireEvent.dblClick(nameOf(container));
        await settle();
        expect(keys.reclaim).toHaveBeenCalledTimes(1);
        expect(nameOf(container).getAttribute("contenteditable")).toBe("true");
    });

    it("the context panel's Rename starts the same rename", async () => {
        keys.reclaim.mockClear();
        const { container } = renderTab();
        fireEvent.contextMenu(container.querySelector(".tab")!);
        const rename = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((b) => b.textContent?.trim() === "Rename")!;
        fireEvent.click(rename);
        await settle();
        expect(keys.reclaim).toHaveBeenCalledTimes(1);
        expect(nameOf(container).getAttribute("contenteditable")).toBe("true");
    });

    it("saves what was typed when the name loses focus", async () => {
        vi.mocked(ObjectService.UpdateTabName).mockClear();
        const { container } = renderTab();
        fireEvent.dblClick(nameOf(container));
        await settle();
        nameOf(container).innerText = "  Release  ";
        fireEvent.blur(nameOf(container));
        await settle();
        expect(ObjectService.UpdateTabName).toHaveBeenCalledWith("tab-1", "Release");
        expect(nameOf(container).getAttribute("contenteditable")).toBe("false");
    });

    it("saves nothing for a name left as it was, an emptied one, or a blur when no rename is open", async () => {
        vi.mocked(ObjectService.UpdateTabName).mockClear();
        const { container } = renderTab();
        fireEvent.blur(nameOf(container)); // no rename open
        fireEvent.dblClick(nameOf(container));
        await settle();
        nameOf(container).innerText = "   ";
        fireEvent.blur(nameOf(container));
        await settle();
        expect(ObjectService.UpdateTabName).not.toHaveBeenCalled();
        expect(nameOf(container).innerText).toBe("Tab One");
    });

    it("still opens for editing when the host cannot hand the keyboard back", async () => {
        keys.reclaim.mockRejectedValueOnce(new Error("no host"));
        const { container } = renderTab();
        fireEvent.dblClick(nameOf(container));
        await settle();
        expect(nameOf(container).getAttribute("contenteditable")).toBe("true");
    });
});
