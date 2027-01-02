// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The widget bar's Warden / Memory / Connectors entries focus the pane already open in the shown tab
 * instead of opening another; a pane in another tab (or window) is left there and a new one opens here,
 * so a click never switches tabs. A pane the person minimized, or one that is a background tab of a
 * pane's stack, has to be shown first: `focusNode` alone leaves it collapsed or hidden. The pane brought
 * back then flashes (the locate flash), so a click on a pane already on screen answers with something.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const calls: string[] = [];
const layout = vi.hoisted(() => ({
    nodes: new Map<string, { id: string; minimized?: boolean }>(),
    magnified: undefined as string | undefined,
    model: {
        get magnifiedNodeId() {
            return layout.magnified;
        },
        getNodeByBlockId: (blockId: string) => layout.nodes.get(blockId),
        // The shown tab, with the maximized pane in its tree: what a restore's cover over the tab needs to go up.
        treeState: { rootNode: { id: "root", children: [{ id: "node-big" }] } },
        tabAtom: () => ({ oid: "tab-1" }),
        focusNode: (id: string) => void calls.push(`focus:${id}`),
        magnifyNodeToggle: (id: string, setState?: boolean, focused?: boolean) => {
            calls.push(`unmagnify:${id}:${setState}:${focused}`);
            layout.magnified = undefined;
        },
    },
}));
const createNewPaneBlock = vi.hoisted(() => vi.fn(async () => "new-block"));
const showBlockInPane = vi.hoisted(() => vi.fn());
const revealBlock = vi.hoisted(() => vi.fn(async (_id: string, _opts?: unknown) => ({ ok: true }) as { ok: boolean; reason?: string }));

vi.mock("@/layout/index", () => ({ getLayoutModelForStaticTab: () => layout.model }));
vi.mock("@/app/store/global", () => ({ atoms: { activeTabId: () => "tab-1" } }));
vi.mock("./block-layout-actions", () => ({ createNewPaneBlock }));
vi.mock("./shortcuts-recent", () => ({ recordBlockOpened: vi.fn() }));
vi.mock("./block-meta", () => ({ setBlockMeta: vi.fn(async () => {}), setBlockMetaClaiming: vi.fn(async () => {}) }));
vi.mock("./focusManager", () => ({ giveBlockFocus: (id: string) => void calls.push(`give:${id}`) }));
vi.mock("@/app/util/pane-locate", () => ({ emitPaneLocate: (id: string, opts?: unknown) => void calls.push(`flash:${id}${opts ? ":" + JSON.stringify(opts) : ""}`) }));
vi.mock("./block-atom-cache", () => ({ cleanupBlockAtomCache: vi.fn() }));
// The scope of a view is read from the window's config, which this test has no window for.
vi.mock("./widget-singleton", () => ({ paneScope: () => "window" }));
vi.mock("@/app/util/reveal-app-scope", () => ({ appRevealDeps: {} }));
/** Panes open in the window but not mounted (an inactive tab of a pane's stack), by view; `shown` when in the shown tab. */
const unmounted = vi.hoisted(() => new Map<string, { id: string; shown: boolean }>());
const searched = vi.hoisted(() => [] as unknown[]);
const strays = vi.hoisted(() => new Set<string>());
/** The failure notices a click left to the person: `block:reason`. */
const told = vi.hoisted(() => [] as string[]);
vi.mock("@/app/util/reveal-block", () => ({
    findOpenBlockByView: async (view: string, _identity?: string, opts?: { shownTabOnly?: boolean }) => {
        searched.push(opts);
        const found = unmounted.get(view);
        return found && (found.shown || !opts?.shownTabOnly) ? found.id : null;
    },
    isUnplacedInShownTab: async (id: string) => strays.has(id),
    tellRevealFailure: (id: string, failure: { reason: string }) => void told.push(`${id}:${failure.reason}`),
    revealBlock: async (id: string, opts?: unknown) => {
        calls.push(`reveal:${id}`);
        return revealBlock(id, opts);
    },
    showBlockInPane: (...args: unknown[]) => {
        calls.push(`show:${(args[1] as { id: string }).id}:${args[2]}`);
        showBlockInPane(...args);
    },
}));

import { openOrFocusPaneIdByView, registerBlockComponentModel, unregisterBlockComponentModel } from "./block-component-registry";
import { __resetTabSwitchCover, tabSwitchCover } from "./tab-switch-cover";

const register = (blockId: string, viewType: string) =>
    registerBlockComponentModel(blockId, { viewModel: { viewType, blockId } } as any);

describe("openOrFocusPaneIdByView", () => {
    beforeEach(() => {
        calls.length = 0;
        showBlockInPane.mockClear();
        revealBlock.mockClear();
        revealBlock.mockResolvedValue({ ok: true });
        createNewPaneBlock.mockClear();
        searched.length = 0;
    });
    afterEach(() => {
        layout.nodes.clear();
        layout.magnified = undefined;
        unmounted.clear();
        strays.clear();
        told.length = 0;
        __resetTabSwitchCover();
        for (const id of ["warden-1", "mem-1", "settings-1", "drone-1", "drone-2"]) unregisterBlockComponentModel(id);
    });

    it("shows a minimized pane before it focuses it, instead of opening another", async () => {
        register("warden-1", "warden");
        layout.nodes.set("warden-1", { id: "node-w", minimized: true });
        expect(await openOrFocusPaneIdByView("warden")).toBe("warden-1");
        expect(calls).toEqual(["show:node-w:warden-1", "focus:node-w", "give:warden-1", `flash:warden-1:{"again":true}`]);
        expect(createNewPaneBlock).not.toHaveBeenCalled();
    });

    it("flashes the pane it brings back in this tab, even one already on screen and focused", async () => {
        register("settings-1", "settings");
        layout.nodes.set("settings-1", { id: "node-s" });
        expect(await openOrFocusPaneIdByView("settings")).toBe("settings-1");
        // A focus flash: the pane is focused by this path, so the flash waits for and follows that focus.
        expect(calls.at(-1)).toBe('flash:settings-1:{"again":true}');
    });

    it("shows a background member of a stack through the pane's node and its own block id", async () => {
        register("mem-1", "memory");
        layout.nodes.set("mem-1", { id: "stack-node" });
        expect(await openOrFocusPaneIdByView("memory")).toBe("mem-1");
        expect(calls[0]).toBe("show:stack-node:mem-1");
    });

    it("opens a new pane here for a pane mounted in another tab, without switching tabs", async () => {
        register("warden-1", "warden");
        expect(await openOrFocusPaneIdByView("warden")).toBe("new-block");
        expect(calls).toEqual([]);
        expect(revealBlock).not.toHaveBeenCalled();
        expect(createNewPaneBlock).toHaveBeenCalledTimes(1);
    });

    it("prefers the pane in this tab over one in another tab", async () => {
        register("warden-1", "warden");
        register("warden-2", "warden");
        layout.nodes.set("warden-2", { id: "node-2" });
        expect(await openOrFocusPaneIdByView("warden")).toBe("warden-2");
        expect(revealBlock).not.toHaveBeenCalled();
        unregisterBlockComponentModel("warden-2");
    });

    it("keeps a cross-link in the pane it was clicked in when two Drone panes are open", async () => {
        register("drone-1", "drone");
        register("drone-2", "drone");
        layout.nodes.set("drone-1", { id: "node-d1" });
        layout.nodes.set("drone-2", { id: "node-d2" });
        expect(await openOrFocusPaneIdByView("drone", undefined, undefined, { originBlockId: "drone-2" })).toBe("drone-2");
        expect(calls).toContain("focus:node-d2");
        expect(calls).not.toContain("focus:node-d1");
        expect(calls).toContain("give:drone-2");
        expect(calls).not.toContain("give:drone-1");
    });

    it("keeps a stack member of this tab when it was only slow or a newer click took over, instead of opening a copy", async () => {
        unmounted.set("warden", { id: "warden-1", shown: true });
        for (const reason of ["superseded", "layout-timeout", "mismatch"]) {
            revealBlock.mockResolvedValue({ ok: false, reason });
            expect(await openOrFocusPaneIdByView("warden")).toBe("warden-1");
        }
        expect(createNewPaneBlock).not.toHaveBeenCalled();
        expect(told).toEqual(["warden-1:superseded", "warden-1:layout-timeout", "warden-1:mismatch"]);
        told.length = 0;
        revealBlock.mockResolvedValue({ ok: false, reason: "gone" });
        expect(await openOrFocusPaneIdByView("warden")).toBe("new-block");
        expect(told).toEqual([]);
    });

    it("brings an inactive tab of a pane's stack to the front instead of opening a copy of it", async () => {
        unmounted.set("memory", { id: "mem-stacked", shown: true }); // open, but unmounted: not in the component registry
        expect(await openOrFocusPaneIdByView("memory")).toBe("mem-stacked");
        expect(calls).toEqual(["reveal:mem-stacked"]);
        expect(revealBlock).toHaveBeenCalledWith("mem-stacked", { source: "widget", localOnly: true, quiet: true });
        expect(searched).toEqual([{ shownTabOnly: true }]);
        expect(createNewPaneBlock).not.toHaveBeenCalled();
    });

    it("opens a new pane here for an unmounted pane of another tab, and never reveals it", async () => {
        unmounted.set("memory", { id: "mem-far", shown: false });
        expect(await openOrFocusPaneIdByView("memory")).toBe("new-block");
        expect(revealBlock).not.toHaveBeenCalled();
        expect(createNewPaneBlock).toHaveBeenCalledTimes(1);
    });

    it("opens a new pane once the layout was waited for and still has no pane for the tab's block of the view", async () => {
        unmounted.set("vault", { id: "vault-stray", shown: true });
        strays.add("vault-stray");
        revealBlock.mockResolvedValue({ ok: false, reason: "unplaced" });
        expect(await openOrFocusPaneIdByView("vault")).toBe("new-block");
        expect(revealBlock).toHaveBeenCalledTimes(1);
        expect(createNewPaneBlock).toHaveBeenCalledTimes(1);
        expect(told).toEqual([]);
    });

    it("shows, and does not copy, a block whose pane is still being placed when the layout catches up in the wait", async () => {
        unmounted.set("vault", { id: "vault-placing", shown: true });
        strays.add("vault-placing");
        expect(await openOrFocusPaneIdByView("vault")).toBe("vault-placing");
        expect(revealBlock).toHaveBeenCalledTimes(1);
        expect(createNewPaneBlock).not.toHaveBeenCalled();
    });

    it("opens a new pane only when the shown tab has none, mounted or not", async () => {
        expect(await openOrFocusPaneIdByView("memory")).toBe("new-block");
        expect(createNewPaneBlock).toHaveBeenCalledTimes(1);
    });
    it("opens one Settings pane in this window however many times it is asked, and shows it each time after", async () => {
        // The first ask creates it (the pane then mounts); the next two find it in this tab.
        createNewPaneBlock.mockImplementationOnce(async () => {
            register("settings-1", "settings");
            layout.nodes.set("settings-1", { id: "node-s" });
            return "settings-1";
        });
        const def = { meta: { view: "settings", "settings:section": "browser" } };
        const focusMeta = { "settings:section": "browser" };
        for (let click = 0; click < 3; click++) expect(await openOrFocusPaneIdByView("settings", def as any, focusMeta as any)).toBe("settings-1");
        expect(createNewPaneBlock).toHaveBeenCalledTimes(1);
        expect(calls.filter((c) => c.startsWith("focus:"))).toEqual(["focus:node-s", "focus:node-s"]);
        // The new pane is not flashed from here (it is new, not located); the two shows are.
        expect(calls.filter((c) => c.startsWith("flash:"))).toEqual(['flash:settings-1:{"again":true}', 'flash:settings-1:{"again":true}']);
    });

    it("goes to a pane mounted in another tab when asked to switch tabs, instead of opening a second one", async () => {
        register("settings-1", "settings");
        expect(await openOrFocusPaneIdByView("settings", undefined, undefined, { switchTabs: true })).toBe("settings-1");
        expect(revealBlock).toHaveBeenCalledWith("settings-1", { source: "widget", localOnly: true, quiet: true });
        expect(createNewPaneBlock).not.toHaveBeenCalled();
    });

    it("goes to an unmounted pane of another tab when asked to switch tabs", async () => {
        unmounted.set("settings", { id: "settings-far", shown: false });
        expect(await openOrFocusPaneIdByView("settings", undefined, undefined, { switchTabs: true })).toBe("settings-far");
        expect(calls).toEqual(["reveal:settings-far"]);
        expect(createNewPaneBlock).not.toHaveBeenCalled();
    });

    it("still prefers the pane in this tab when asked to switch tabs, and opens one only when none is in the window", async () => {
        register("settings-far", "settings");
        register("settings-1", "settings");
        layout.nodes.set("settings-1", { id: "node-s" });
        expect(await openOrFocusPaneIdByView("settings", undefined, undefined, { switchTabs: true })).toBe("settings-1");
        expect(revealBlock).not.toHaveBeenCalled();
        unregisterBlockComponentModel("settings-far");
        unregisterBlockComponentModel("settings-1");
        layout.nodes.clear();
        expect(await openOrFocusPaneIdByView("settings", undefined, undefined, { switchTabs: true })).toBe("new-block");
    });

    it("uses the shared best-fit opener for a first view open", async () => {
        layout.magnified = "node-big";
        expect(await openOrFocusPaneIdByView("memory")).toBe("new-block");
        expect(createNewPaneBlock).toHaveBeenCalledWith({ meta: { view: "memory" } });
        expect(calls).toEqual([]);
        expect(tabSwitchCover().phase).toBe("hidden");
    });

    it("leaves a magnified pane alone when the pane asked for is one already open", async () => {
        register("settings-1", "settings");
        layout.nodes.set("settings-1", { id: "node-s" });
        layout.magnified = "node-s";
        await openOrFocusPaneIdByView("settings");
        expect(calls.some((c) => c.startsWith("unmagnify:"))).toBe(false);
    });

    it("does not touch the layout when nothing is magnified", async () => {
        await openOrFocusPaneIdByView("memory");
        expect(calls).toEqual([]);
    });
});
