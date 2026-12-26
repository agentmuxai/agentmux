// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The kept command palette: built once after the window's first idle moment and hidden, so a press only shows it.
// Closed, it is in the page (its rows built) but hidden and inert, takes no part in the airspace clip and does not
// listen to the window's keys; opened, it is shown, takes the keys and the caret, starts clean, and goes last in the
// body so a dialog that was built before the press does not cover it; closed again, it is hidden and nothing is torn down.

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => {
    // jsdom has no `inert`: the region lock only inerts a page's elements where the browser has it.
    if (!("inert" in HTMLElement.prototype)) Object.defineProperty(HTMLElement.prototype, "inert", {
            configurable: true,
            get() {
                return this.hasAttribute("inert");
            },
            set(on: boolean) {
                this.toggleAttribute("inert", on);
            },
        });
    return {
    keys: { off: 0, on: 0 },
    clipped: 0,
    /** The dialogs that are holding pinned floating panes under the window now. */
    held: 0,
    commands: Array.from({ length: 40 }, (_, i) => ({ id: `c:${i}`, label: `Command ${i}`, category: "Test", execute: () => {} })),
    };
});

vi.mock("@/app/store/command-registry", () => ({
    commandRegistry: { all: () => h.commands },
    isCommandAvailable: () => true,
}));
vi.mock("./palette-agents", () => ({ usePaletteAgents: () => () => [] }));
vi.mock("./palette-destinations", () => ({ destinationEntries: () => [] }));
vi.mock("./palette-tasks", () => ({ usePaletteTasks: () => () => [] }));
vi.mock("./palette-files", () => ({ FILES_GROUP: "WorkspaceFiles", usePaletteFiles: () => () => [] }));
vi.mock("./palette-vault", () => ({ usePaletteVault: () => () => [] }));
vi.mock("./palette-history", () => ({ usePaletteHistory: () => () => [] }));
vi.mock("./palette-settings", () => ({ peekSettingsEntries: () => [], loadSettingsEntries: async () => {} }));
vi.mock("@/app/store/keymodel", () => ({
    disableGlobalKeybindings: () => void h.keys.off++,
    enableGlobalKeybindings: () => void h.keys.on++,
}));
vi.mock("@/app/keybindings", () => ({ shortcutFor: () => "", isKeyFor: () => false }));
vi.mock("@/app/platform/pane-overlay", () => ({
    useHiddenTabMarker: () => () => undefined,
    // Counts the overlays that are registered at the moment: one per shown modal, none for a kept one while it is closed.
    usePaneOverlay: () => {
        h.clipped++;
        return void 0;
    },
}));
vi.mock("@/app/platform/modal-floaters", () => ({
    holdFloatersBelowModal: () => {
        h.held++;
        return () => void h.held--;
    },
}));

import { Modal } from "@/app/element/modal";
import { ModalsRenderer } from "@/app/modals/modalsrenderer";
import { modalsModel } from "@/app/store/modalmodel";
import { drawnPanels } from "@/app/capture/capture-mask";
import { CommandPaletteReveal, commandPaletteHostBuilt, mountCommandPaletteHost, unmountCommandPaletteHost } from "./command-palette-host";

const root = () => document.querySelector(".command-palette-panel")?.closest<HTMLElement>(".modal-root") ?? null;
const input = () => document.querySelector<HTMLInputElement>(".command-palette-input");
const tick = () => new Promise<void>((r) => setTimeout(r, 0));

beforeEach(() => void render(() => <ModalsRenderer />));

afterEach(async () => {
    for (const m of [...modalsModel.modalsAtom()]) modalsModel.closeModal(m.id);
    // The palette's lock is released after the frame that shows it gone: a lock left would hold into the next test.
    await new Promise<void>((r) => setTimeout(r, 80));
    unmountCommandPaletteHost();
    cleanup();
    document.body.innerHTML = "";
    h.keys = { off: 0, on: 0 };
    h.clipped = 0;
    h.held = 0;
});

describe("the kept command palette", () => {
    it("is built hidden, with its rows, before anything opens it", () => {
        mountCommandPaletteHost();
        expect(commandPaletteHostBuilt()).toBe(true);
        expect(root()).not.toBeNull();
        expect(root()!.hasAttribute("data-closed")).toBe(true);
        expect(root()!.hasAttribute("inert")).toBe(true);
        expect(document.querySelectorAll(".command-palette-item").length).toBeGreaterThan(0);
        // No lock, no clip, and the window's keys stay the window's.
        expect(document.body.style.overflow).not.toBe("hidden");
        expect(h.clipped).toBe(0);
        expect(h.keys).toEqual({ off: 0, on: 0 });
    });

    it("is left out of a window picture while closed, and masked once open", async () => {
        // jsdom has no stylesheet: this is modal.scss's rule for a kept modal.
        document.head.insertAdjacentHTML("beforeend", "<style id='kept'>.modal-root[data-closed] { visibility: hidden; }</style>");
        mountCommandPaletteHost();
        expect(drawnPanels(document)).toHaveLength(0);
        modalsModel.openModal(CommandPaletteReveal);
        await tick();
        expect(drawnPanels(document)).toHaveLength(1);
        document.getElementById("kept")?.remove();
    });

    it("mounts once", () => {
        mountCommandPaletteHost();
        mountCommandPaletteHost();
        expect(document.querySelectorAll(".command-palette-panel").length).toBe(1);
    });

    it("an open only shows it: the same panel and the same rows, now reachable and clipped, with the keys taken", async () => {
        mountCommandPaletteHost();
        const panel = document.querySelector(".command-palette-panel");
        const firstRow = document.querySelector(".command-palette-item");
        modalsModel.openModal(CommandPaletteReveal);
        await tick();
        expect(root()!.hasAttribute("data-closed")).toBe(false);
        expect(root()!.hasAttribute("inert")).toBe(false);
        expect(document.querySelector(".command-palette-panel")).toBe(panel);
        expect(document.querySelector(".command-palette-item")).toBe(firstRow);
        expect(document.querySelectorAll(".command-palette-panel").length).toBe(1);
        expect(h.clipped).toBe(1);
        expect(h.keys.off).toBe(1);
        expect(modalsModel.hasOpenModals()).toBe(true);
    });

    it("a close hides it again, keeps what is built and gives the keys back", async () => {
        mountCommandPaletteHost();
        const panel = document.querySelector(".command-palette-panel");
        const handle = modalsModel.openModal(CommandPaletteReveal);
        await tick();
        handle.close();
        await tick();
        expect(root()!.hasAttribute("data-closed")).toBe(true);
        expect(root()!.hasAttribute("inert")).toBe(true);
        expect(document.querySelector(".command-palette-panel")).toBe(panel);
        expect(h.keys).toEqual({ off: 1, on: 1 });
        expect(modalsModel.hasOpenModals()).toBe(false);
    });

    it("starts clean at each showing: nothing typed, its first row selected", async () => {
        mountCommandPaletteHost();
        const handle = modalsModel.openModal(CommandPaletteReveal);
        await tick();
        const field = input()!;
        field.value = "command 3";
        field.dispatchEvent(new InputEvent("input", { bubbles: true }));
        await tick();
        expect(document.querySelectorAll(".command-palette-item").length).toBeLessThan(40);
        handle.close();
        await tick();
        modalsModel.openModal(CommandPaletteReveal);
        await tick();
        expect(input()!.value).toBe("");
        expect(document.querySelectorAll(".command-palette-item").length).toBeGreaterThanOrEqual(24);
        expect(document.querySelector(".command-palette-item.selected")?.id).toBe(document.querySelector(".command-palette-item")?.id);
    });

    it("goes last in the body when shown, so a dialog built before the press does not cover it", async () => {
        mountCommandPaletteHost();
        const dialog = document.createElement("div");
        dialog.innerHTML = '<div class="modal-root">a dialog</div>';
        document.body.append(dialog);
        modalsModel.openModal(CommandPaletteReveal);
        await tick();
        const boxOf = root()!.parentElement!;
        expect(document.body.lastElementChild).toBe(boxOf);
    });

    it("an open leaves the page as it was, and a close does too", async () => {
        mountCommandPaletteHost();
        const page = document.createElement("main");
        document.body.append(page);
        const handle = modalsModel.openModal(CommandPaletteReveal);
        await tick();
        expect(page.hasAttribute("inert")).toBe(false);
        expect(document.body.style.overflow).not.toBe("hidden");
        handle.close();
        await tick();
        expect(page.hasAttribute("inert")).toBe(false);
    });

    it("does not release a lock another dialog holds when it closes", async () => {
        const { acquireRegionLock, releaseRegionLock } = await import("@/app/element/modal-region-lock");
        mountCommandPaletteHost();
        const page = document.createElement("main");
        document.body.append(page);
        acquireRegionLock(document.body);
        const handle = modalsModel.openModal(CommandPaletteReveal);
        await tick();
        handle.close();
        await new Promise<void>((r) => setTimeout(r, 80));
        expect(page.hasAttribute("inert")).toBe(true);
        releaseRegionLock(document.body);
        expect(page.hasAttribute("inert")).toBe(false);
    });

    it("is not made inert by a lock taken while it is closed (a dialog opened over the window)", async () => {
        const { acquireRegionLock, releaseRegionLock } = await import("@/app/element/modal-region-lock");
        mountCommandPaletteHost();
        const page = document.createElement("main");
        document.body.append(page);
        acquireRegionLock(document.body);
        expect(page.hasAttribute("inert")).toBe(true);
        // The box around the kept palette is left alone: closed, it is inert by its own mark, and opened it must not be.
        expect(root()!.parentElement!.hasAttribute("inert")).toBe(false);
        releaseRegionLock(document.body);
    });

    it("a press before it is built builds the palette in place, as it always did", async () => {
        expect(commandPaletteHostBuilt()).toBe(false);
        modalsModel.openModal(CommandPaletteReveal);
        await tick();
        expect(root()!.hasAttribute("data-closed")).toBe(false);
        expect(document.querySelectorAll(".command-palette-item").length).toBeGreaterThan(0);
        for (const m of [...modalsModel.modalsAtom()]) modalsModel.closeModal(m.id);
        await tick();
        expect(root()).toBeNull();
    });
});

// A floating pane set to stay on top steps under its window while a dialog is up. The palette is not such a dialog.
describe("the command palette and pinned floating panes", () => {
    const openDialog = () =>
        modalsModel.openModal((p: { close: () => void }) => (
            <Modal open={true} onClose={p.close} ariaLabel="A dialog">
                <button type="button">OK</button>
            </Modal>
        ));

    it("leaves them on top while it is open, built beforehand or on the press", async () => {
        for (const built of [true, false]) {
            if (built) mountCommandPaletteHost();
            else unmountCommandPaletteHost();
            const palette = modalsModel.openModal(CommandPaletteReveal);
            await tick();
            expect(input()).not.toBeNull();
            expect(h.held).toBe(0);
            palette.close();
            await tick();
            expect(h.held).toBe(0);
        }
    });

    it("lets a dialog take them down, as before", async () => {
        const dialog = openDialog();
        await tick();
        expect(h.held).toBe(1);
        dialog.close();
        await tick();
        expect(h.held).toBe(0);
    });

    it("lets a dialog that opens over it take them down, also after the palette has gone", async () => {
        mountCommandPaletteHost();
        const palette = modalsModel.openModal(CommandPaletteReveal);
        await tick();
        const dialog = openDialog();
        await tick();
        expect(h.held).toBe(1);
        palette.close();
        await tick();
        expect(h.held).toBe(1);
        dialog.close();
        await tick();
        expect(h.held).toBe(0);
    });

    it("changes nothing when it opens and closes over a dialog", async () => {
        mountCommandPaletteHost();
        const dialog = openDialog();
        await tick();
        const palette = modalsModel.openModal(CommandPaletteReveal);
        await tick();
        expect(h.held).toBe(1);
        palette.close();
        await tick();
        expect(h.held).toBe(1);
        dialog.close();
        await tick();
        expect(h.held).toBe(0);
    });
});
