// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * With the pinned pane in use over another tab, a pane shortcut acts on the pinned pane, not on the showing tab's
 * focused pane.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    focus: new Map<string, ReturnType<typeof vi.fn>>(),
    search: new Map<string, ReturnType<typeof vi.fn>>(),
    switchConnection: new Map<string, ReturnType<typeof vi.fn>>(),
    pinnedModel: { name: "pinned" },
    swap: vi.fn(),
    toggleVoice: vi.fn(),
    openPaneModal: vi.fn(),
}));

vi.mock("@/app/hook/useVoiceInput", () => ({ getVoiceSession: () => null, toggleVoiceFor: h.toggleVoice }));
vi.mock("@/util/host-caps", () => ({ hostHas: () => true }));
vi.mock("@/app/store/view-actions", () => ({ countBasicTerms: () => 0 }));
vi.mock("@/app/store/global", () => ({ atoms: {}, settingsAtom: () => ({}), setIsTermMultiInput: vi.fn() }));
vi.mock("@/app/store/tab-actions", () => ({ createTab: vi.fn() }));
vi.mock("@/app/store/block-layout-actions", () => ({ replaceBlock: vi.fn() }));
vi.mock("@/app/store/pane-requests", () => ({ openPaneModal: h.openPaneModal, paneRequests: { of: () => [] } }));
vi.mock("@/app/store/block-component-registry", () => ({
    getBlockComponentModel: (id: string) => ({
        openSwitchConnection: h.switchConnection.get(id),
        viewModel: {
            viewType: "agent",
            giveFocus: h.focus.get(id),
            voiceHandle: () => id,
            searchAtoms: { isOpen: Object.assign(() => false, { _set: h.search.get(id) }) },
        },
    }),
    getFocusedBlockId: () => "b1",
    openOrFocusPaneByView: vi.fn(),
}));
vi.mock("@/app/store/pin-focus", () => ({ focusedPaneBlockId: () => "p1", focusedLayoutModel: () => h.pinnedModel }));
vi.mock("@/app/store/zoom", () => ({ zoomAllPanesReset: vi.fn(), zoomIn: vi.fn(), zoomOut: vi.fn(), zoomReset: vi.fn() }));
vi.mock("@/app/tab/tab-rename-request", () => ({ requestTabRename: vi.fn() }));
vi.mock("@/app/agent-model/composer-focus", () => ({ requestComposerFocus: vi.fn() }));
vi.mock("@/layout/lib/layoutKeyboard", () => ({ resizeFocusedInDirection: vi.fn(), swapFocusedInDirection: h.swap }));
vi.mock("@/layout/index", () => ({ getLayoutModelForStaticTab: () => ({}), NavigateDirection: { Up: 0, Down: 2, Left: 3, Right: 1 } }));
vi.mock("./modalmodel", () => ({ modalsModel: { hasOpenModals: () => false, closeTopModal: vi.fn() }, openModal: vi.fn() }));
vi.mock("@/app/modals/command-palette-host", () => ({ CommandPaletteReveal: {}, commandPaletteHostBuilt: () => false, mountCommandPaletteHost: () => {} }));
vi.mock("@/app/modals/replace-pane-confirm", () => ({ ReplacePaneConfirm: {} }));
vi.mock("./keymodel-blockcreate", () => ({ handleCmdN: vi.fn(), handleSplitHorizontal: vi.fn(), handleSplitVertical: vi.fn() }));
vi.mock("./keymodel-nav", () => ({ getFocusedBlockInStaticTab: () => "b1" }));
vi.mock("@/app/keybindings/registry", () => ({ setUserKeybindings: () => [], validEntries: () => [] }));
vi.mock("./command-registry", () => ({ commandRegistry: { run: vi.fn(() => false), get: () => null } }));
vi.mock("./window-appearance", () => ({ openNewWindowFromHere: vi.fn() }));

import { keyCommands } from "./keymodel-dispatch";
import { registerGlobalKeys } from "./keymodel";

const press = (command: string) => keyCommands.get(command)!({ repeat: false } as never);

beforeEach(() => {
    for (const map of [h.focus, h.search, h.switchConnection]) {
        map.clear();
        map.set("p1", vi.fn(() => true));
        map.set("b1", vi.fn(() => true));
    }
    h.swap.mockReset();
    h.toggleVoice.mockReset();
    h.openPaneModal.mockReset();
    registerGlobalKeys();
});

describe("pane shortcuts while working in the pinned pane", () => {
    it.each([
        ["agent:focusComposer", h.focus],
        ["pane:find", h.search],
        ["pane:changeConnection", h.switchConnection],
    ])("%s acts on the pinned block", (command, seen) => {
        press(command);
        expect(seen.get("p1")).toHaveBeenCalled();
        expect(seen.get("b1")).not.toHaveBeenCalled();
    });

    it("dictates into the pinned block", () => {
        press("pane:voice");
        expect(h.toggleVoice).toHaveBeenCalledWith("p1", "p1");
    });

    it("asks to replace the pinned block", () => {
        press("pane:replaceWithLauncher");
        expect(h.openPaneModal.mock.calls[0]?.[0]).toBe("p1");
    });

    it("swaps in the pinned pane's own layout", () => {
        press("pane:swap:left");
        expect(h.swap).toHaveBeenCalledWith(h.pinnedModel, 3);
    });
});
