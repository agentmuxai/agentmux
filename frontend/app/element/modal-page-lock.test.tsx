// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a modal does to the page behind it. Making the page inert is a restyle of everything it covers, on the open and on
 * the close (hundreds of milliseconds on a window of tens of thousands of elements), so a window or tab modal leaves the
 * page as it was: the backdrop takes a press outside, the sentinels take Tab, and the modal keeps the caret itself. A
 * pane's modal still locks its pane. `lockPage` decides either way.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/platform/pane-overlay", () => ({ usePaneOverlay: () => {} }));
vi.mock("@/app/store/focusManager", () => ({
    focusManager: { blockFocusAtom: () => null, ensureSelectionFocused: () => {} },
}));

import { Modal, type ModalProps } from "./modal";
import { ModalLayer } from "./ModalLayer";

// The page lock marks the body's children inert only where the engine has the property, and decides when it loads.
vi.hoisted(() => {
    Object.defineProperty(HTMLElement.prototype, "inert", {
        configurable: true,
        get(this: HTMLElement) {
            return this.hasAttribute("inert");
        },
        set(this: HTMLElement, v: boolean) {
            this.toggleAttribute("inert", v);
        },
    });
});

afterEach(() => {
    cleanup();
    document.body.innerHTML = "";
    document.body.removeAttribute("style");
});

const nextFrame = () => new Promise<void>((r) => requestAnimationFrame(() => r()));

function openModal(props: Partial<ModalProps> = {}) {
    const [open, setOpen] = createSignal(true);
    const view = render(() => (
        <Modal open={open()} onClose={() => setOpen(false)} ariaLabel="A dialog" {...props}>
            <button>Inside</button>
        </Modal>
    ));
    return { ...view, open, setOpen };
}

describe("a window modal", () => {
    it("leaves the page as it was, open and closed", async () => {
        const page = document.createElement("main");
        document.body.append(page);
        const { setOpen } = openModal();
        await nextFrame();
        expect(page.hasAttribute("inert")).toBe(false);
        expect(document.body.style.overflow).not.toBe("hidden");
        setOpen(false);
        await nextFrame();
        expect(page.hasAttribute("inert")).toBe(false);
    });

    it("still takes the caret, and a press outside the panel closes it and reaches nothing else", async () => {
        const page = document.createElement("main");
        const behind = vi.fn();
        page.onclick = behind;
        document.body.append(page);
        const { open } = openModal();
        await nextFrame();
        expect(document.activeElement?.closest(".modal-root")).not.toBeNull();
        const backdrop = document.querySelector<HTMLElement>(".modal-backdrop")!;
        fireEvent.pointerDown(backdrop);
        fireEvent.click(backdrop);
        expect(open()).toBe(false);
        expect(behind).not.toHaveBeenCalled();
    });

    it("sends back a field behind that takes focus while it is open", async () => {
        const behind = document.createElement("textarea");
        document.body.append(behind);
        openModal();
        await nextFrame();
        const inside = document.querySelector<HTMLButtonElement>(".modal-panel button")!;
        inside.focus();
        behind.focus();
        expect(document.activeElement).toBe(inside);
    });

    it("locks the page when it asks to (`lockPage`)", async () => {
        const page = document.createElement("main");
        document.body.append(page);
        const { setOpen } = openModal({ lockPage: true });
        await nextFrame();
        expect(page.hasAttribute("inert")).toBe(true);
        expect(document.body.style.overflow).toBe("hidden");
        setOpen(false);
        await nextFrame();
        expect(page.hasAttribute("inert")).toBe(false);
    });
});

describe("a tab's modal", () => {
    it("sends back a field in the tab it covers, and leaves one outside it (the tab bar) alone", async () => {
        const bar = document.createElement("input");
        document.body.append(bar);
        const [open, setOpen] = createSignal(true);
        const view = render(() => (
            <ModalLayer scope="tab" fill>
                <input data-testid="tab-field" />
                <Modal open={open()} onClose={() => setOpen(false)} scope="tab" ariaLabel="A viewer">
                    <button>Close</button>
                </Modal>
            </ModalLayer>
        ));
        await nextFrame();
        const inside = document.querySelector<HTMLButtonElement>(".modal-panel button")!;
        inside.focus();
        view.getByTestId("tab-field").focus();
        expect(document.activeElement).toBe(inside);
        bar.focus();
        expect(document.activeElement).toBe(bar);
    });
});

describe("a pane's modal", () => {
    it("still locks its pane, and nothing outside it", async () => {
        const outside = document.createElement("aside");
        document.body.append(outside);
        const [open, setOpen] = createSignal(true);
        const view = render(() => (
            <ModalLayer scope="pane" fill>
                <div data-testid="pane-content">content</div>
                <Modal open={open()} onClose={() => setOpen(false)} scope="pane" ariaLabel="A question">
                    <button>Yes</button>
                </Modal>
            </ModalLayer>
        ));
        await nextFrame();
        expect(view.getByTestId("pane-content").hasAttribute("inert")).toBe(true);
        expect(outside.hasAttribute("inert")).toBe(false);
        setOpen(false);
        await nextFrame();
        expect(view.getByTestId("pane-content").hasAttribute("inert")).toBe(false);
    });
});
