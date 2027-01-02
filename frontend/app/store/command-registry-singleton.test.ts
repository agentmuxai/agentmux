// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The palette's open entries follow the same singleton rule as the widget bar: one that is a
 * singleton brings back the pane already open, a "New ..." entry or a Shift on the entry opens another.
 */

import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    openOrFocusPaneByView: vi.fn(() => Promise.resolve()),
    createBlock: vi.fn(() => Promise.resolve("new-block")),
    createNewPaneBlock: vi.fn(() => Promise.resolve("new-pane-block")),
    openSection: vi.fn((_view: string, _section: string, _via?: string) => Promise.resolve()),
    openView: vi.fn((_view: string, _via?: string) => Promise.resolve()),
    singleton: true,
}));
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneByView: h.openOrFocusPaneByView }));
vi.mock("@/app/store/widget-singleton", () => ({ isSingletonView: () => h.singleton }));
vi.mock("@/app/store/block-layout-actions", () => ({
    createBlock: h.createBlock,
    createNewPaneBlock: h.createNewPaneBlock,
}));
vi.mock("@/app/deeplinks/open-view", () => ({ openSectionForPerson: h.openSection, openViewForPerson: h.openView }));

import { commandRegistry, registerDefaultCommands } from "./command-registry";

registerDefaultCommands();

afterEach(() => {
    h.openOrFocusPaneByView.mockClear();
    h.createBlock.mockClear();
    h.createNewPaneBlock.mockClear();
    h.openSection.mockClear();
    h.openView.mockClear();
    h.singleton = true;
});

describe("the palette's open entries", () => {
    it("routes Open Agent through best-fit placement", async () => {
        await commandRegistry.get("open:agent")!.execute();
        expect(h.createNewPaneBlock).toHaveBeenCalledWith({
            meta: { view: "agent", controller: "cmd", cmd: "", "cmd:args": [], "cmd:interactive": true, "cmd:runonstart": false },
        });
        expect(h.createBlock).not.toHaveBeenCalled();
    });

    it("routes Open Terminal through best-fit placement", async () => {
        await commandRegistry.get("open:terminal")!.execute();
        expect(h.createNewPaneBlock).toHaveBeenCalledWith({ meta: { view: "term", controller: "shell" } });
        expect(h.createBlock).not.toHaveBeenCalled();
    });

    it("routes Open Remotes through best-fit placement", async () => {
        await commandRegistry.get("open:remotes")!.execute();
        expect(h.createNewPaneBlock).toHaveBeenCalledWith({ meta: { view: "connectors", "connectors:section": "remotes" } });
        expect(h.createBlock).not.toHaveBeenCalled();
    });

    it.each([
        ["open:tower", "tower"],
        ["open:help", "help"],
        ["open:audit", "audit"],
    ])("%s brings back the open %s pane", async (id, view) => {
        await commandRegistry.get(id)!.execute();
        expect(h.openOrFocusPaneByView).toHaveBeenCalledWith(view, { meta: { view } });
        expect(h.createBlock).not.toHaveBeenCalled();
    });

    // The entries the deep-link registry names (palette-destination-commands.ts) go through the resolver.
    it.each([
        ["open:swarm", "swarm"],
        ["open:kanban", "kanban"],
        ["open:vault", "vault"],
        ["app:settings", "settings"],
    ])("%s brings back the open %s pane through the resolver", async (id, view) => {
        await commandRegistry.get(id)!.execute();
        await Promise.resolve();
        expect(h.openView).toHaveBeenCalledWith(view, "palette");
        expect(h.createBlock).not.toHaveBeenCalled();
    });

    it("open:history, kept for a saved key binding, opens the Audit pane on Conversations and is not in the palette", async () => {
        const command = commandRegistry.get("open:history")!;
        expect(command.hidden).toBe(true);
        await command.execute();
        // Through the resolver: agentmux://audit/conversations, which switches an Audit pane already open.
        expect(h.openSection).toHaveBeenCalledWith("audit", "conversations", "palette");
        expect(h.openOrFocusPaneByView).not.toHaveBeenCalled();
    });

    it("open:history on Shift opens another Audit pane on Conversations", async () => {
        await commandRegistry.get("open:history")!.execute({ forceNew: true });
        expect(h.createNewPaneBlock).toHaveBeenCalledWith({ meta: { view: "audit", "audit:section": "conversations" } });
        expect(h.openSection).not.toHaveBeenCalled();
    });

    it("opens a new pane on Shift", async () => {
        await commandRegistry.get("open:help")!.execute({ forceNew: true });
        expect(h.createNewPaneBlock).toHaveBeenCalledWith({ meta: { view: "help" } });
        expect(h.openOrFocusPaneByView).not.toHaveBeenCalled();
    });

    it.each(["new:tower", "new:help", "new:swarm", "new:kanban"])("%s always opens a new pane", async (id) => {
        await commandRegistry.get(id)!.execute();
        expect(h.createNewPaneBlock).toHaveBeenCalledTimes(1);
        expect(h.openOrFocusPaneByView).not.toHaveBeenCalled();
    });

    it("opens a new pane for an entry whose view is not a singleton", async () => {
        h.singleton = false;
        await commandRegistry.get("open:swarm")!.execute();
        expect(h.createNewPaneBlock).toHaveBeenCalledTimes(1);
        expect(h.openOrFocusPaneByView).not.toHaveBeenCalled();
    });
});
