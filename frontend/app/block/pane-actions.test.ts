// Copyright 2026-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * buildPaneContextMenu — section layout and omission.
 * docs/specs/SPEC_AGENT_SHELL_DRAWER_CONTEXT_MENU_PASTE_AND_REGIONS_2026_09_25.md §2.1, §5.
 *
 * The first describe block is the BASELINE LOCK: it was written against the
 * pre-refactor builder and asserts the exact label/separator sequence, so the
 * section refactor is provably a no-op for every caller that passes no `omit`.
 */

import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/block-layout-actions", () => ({
    createBlockSplitHorizontally: vi.fn(),
    createBlockSplitVertically: vi.fn(),
}));
vi.mock("@/app/store/global", () => ({
    getApi: () => ({ inspectElementAt: vi.fn() }),
}));
vi.mock("@/util/clipboard", () => ({ readText: vi.fn(), writeText: vi.fn() }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: vi.fn() }));
const devMode = vi.hoisted(() => ({ on: true }));
vi.mock("@/app/store/dev-mode", () => ({ devModeOn: () => devMode.on }));

import { buildPaneContextMenu, type PaneMenuSection } from "./pane-actions";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { stubPaneTab } from "./pane-tab-test-utils";

// Paste is offered for a view that declares `acceptsInput` (Pane Tab contract
// Phase 5) — as block-registry.ts declares it for the terminal.
registerPaneTab(stubPaneTab("term", { capabilities: { acceptsInput: true } }));

const termBlock = { oid: "b1", meta: { view: "term" } } as unknown as Block;
const agentBlock = { oid: "b2", meta: { view: "agent" } } as unknown as Block;

const opts = (over: Record<string, unknown> = {}) => ({
    onClose: () => {},
    ...over,
});

/** "-" for a separator, otherwise the label. */
const shape = (items: ContextMenuItem[]) => items.map((i) => (i.type === "separator" ? "-" : i.label));

const ALL_SECTIONS: PaneMenuSection[] = ["clipboard", "split", "magnify", "close", "inspect"];

describe("buildPaneContextMenu — what the menu does not offer", () => {
    it("has no Dock Left / Dock Right and no Magnify Pane: those are on the keyboard, the palette and the control bar", () => {
        const labels = shape(buildPaneContextMenu(termBlock, opts({ inspectAt: { x: 1, y: 2 } })));
        for (const gone of ["Dock Left", "Dock Right", "Magnify Pane", "Un-Magnify Pane"]) expect(labels).not.toContain(gone);
    });
});

describe("buildPaneContextMenu — baseline (no omit)", () => {
    it("term pane, with Inspect", () => {
        const menu = buildPaneContextMenu(termBlock, opts({ inspectAt: { x: 1, y: 2 } }));
        expect(shape(menu)).toEqual([
            "Copy",
            "Paste",
            "-",
            "Split",
            "-",
            "Close Pane",
            "-",
            "Inspect Element",
        ]);
    });

    it("dev mode off: no Inspect Element, and no separator left over for it", () => {
        devMode.on = false;
        try {
            const menu = buildPaneContextMenu(termBlock, opts({ inspectAt: { x: 1, y: 2 } }));
            expect(shape(menu)).toEqual(["Copy", "Paste", "-", "Split", "-", "Close Pane"]);
            const only = buildPaneContextMenu(termBlock, opts({ inspectAt: { x: 1, y: 2 }, omit: new Set<PaneMenuSection>(["clipboard", "split", "magnify", "close"]) }));
            expect(shape(only)).toEqual([]);
        } finally {
            devMode.on = true;
        }
    });

    it("agent pane has no Paste; no inspectAt means no Inspect", () => {
        const menu = buildPaneContextMenu(agentBlock, opts());
        expect(shape(menu)).toEqual(["Copy", "-", "Split", "-", "Close Pane"]);
    });
});

describe("buildPaneContextMenu — icons (SPEC_CONTEXT_MENU_ICONS_2026_10_25.md §4)", () => {
    const icons = (items: ContextMenuItem[]) => Object.fromEntries(items.filter((i) => i.type !== "separator").map((i) => [i.label, i.icon]));

    it("gives every row its icon", () => {
        const menu = buildPaneContextMenu(termBlock, opts({ inspectAt: { x: 1, y: 2 } }));
        expect(icons(menu)).toEqual({
            Copy: "copy",
            Paste: "paste",
            Split: undefined,
            "Close Pane": "xmark",
            "Inspect Element": "bug",
        });
    });
});

describe("buildPaneContextMenu — omit", () => {
    it("omitting only Copy keeps Paste: the header menu has no selection to copy", () => {
        const menu = buildPaneContextMenu(termBlock, opts({ omit: new Set<PaneMenuSection>(["copy"]) }));
        expect(shape(menu)).toEqual(["Paste", "-", "Split", "-", "Close Pane"]);
        const agent = buildPaneContextMenu(agentBlock, opts({ omit: new Set<PaneMenuSection>(["copy"]) }));
        expect(shape(agent)).toEqual(["Split", "-", "Close Pane"]);
    });

    it("drops Clipboard and Split, keeping Close/Inspect grouped correctly", () => {
        const menu = buildPaneContextMenu(
            agentBlock,
            opts({ inspectAt: { x: 1, y: 2 }, omit: new Set<PaneMenuSection>(["clipboard", "split"]) })
        );
        expect(shape(menu)).toEqual(["Close Pane", "-", "Inspect Element"]);
    });

    it("omitting only Split leaves no dangling separator", () => {
        const menu = buildPaneContextMenu(agentBlock, opts({ omit: new Set<PaneMenuSection>(["split"]) }));
        expect(shape(menu)).toEqual(["Copy", "-", "Close Pane"]);
    });

    it("omitting everything yields an empty menu", () => {
        const menu = buildPaneContextMenu(termBlock, opts({ inspectAt: { x: 1, y: 2 }, omit: new Set(ALL_SECTIONS) }));
        expect(menu).toEqual([]);
    });

    it("never produces a leading, trailing, or doubled separator for ANY omitted subset", () => {
        for (let mask = 0; mask < 1 << ALL_SECTIONS.length; mask++) {
            const omit = new Set(ALL_SECTIONS.filter((_, i) => mask & (1 << i)));
            const s = shape(buildPaneContextMenu(termBlock, opts({ inspectAt: { x: 1, y: 2 }, omit })));
            const label = `omit=${[...omit].join(",") || "none"}`;
            if (s.length === 0) continue;
            expect(s[0], label).not.toBe("-");
            expect(s[s.length - 1], label).not.toBe("-");
            for (let i = 1; i < s.length; i++) {
                expect(s[i] === "-" && s[i - 1] === "-", label).toBe(false);
            }
        }
    });
});

describe("buildPaneContextMenu — a view's tail and the Pin row (the agent conversation)", () => {
    const pin = [{ label: "Pin to window tab" }] as ContextMenuItem[];
    const tail = [{ label: "More" }] as ContextMenuItem[];
    const moreTail = [{ label: "More", type: "submenu", submenu: [{ label: "Find" }] }] as ContextMenuItem[];

    it("without a tail, Pin sits among the pane actions, as it always did", () => {
        const s = shape(buildPaneContextMenu(termBlock, opts({ pinItems: pin })));
        expect(s).toEqual(["Copy", "Paste", "-", "Split", "-", "Pin to window tab", "Close Pane"]);
    });

    it("with a plain tail, Pin remains directly above it, and Close can be left out", () => {
        const s = shape(
            buildPaneContextMenu(agentBlock, opts({ pinItems: pin, tail, onMinimizeToHeader: () => {}, omit: new Set<PaneMenuSection>(["close"]) }))
        );
        expect(s).toEqual(["Copy", "-", "Split", "-", "Minimize to Header", "-", "Pin to window tab", "More"]);
    });

    it("puts Pin at the top of a More submenu, then its separator and rows", () => {
        const menu = buildPaneContextMenu(agentBlock, opts({ pinItems: pin, tail: moreTail, omit: new Set<PaneMenuSection>(["close"]) }));
        const more = menu.at(-1)!;
        expect(shape(menu)).toEqual(["Copy", "-", "Split", "-", "More"]);
        expect(more.submenu?.map((item) => item.type === "separator" ? "-" : item.label)).toEqual(["Pin to window tab", "-", "Find"]);
    });

    it("keeps More the very last row, below Inspect Element", () => {
        const menu = buildPaneContextMenu(agentBlock, opts({ pinItems: pin, tail: moreTail, inspectAt: { x: 1, y: 2 }, omit: new Set<PaneMenuSection>(["close"]) }));
        expect(shape(menu).slice(-3)).toEqual(["Inspect Element", "-", "More"]);
    });

    it("leaves a More submenu unchanged when there are no pin rows", () => {
        const tailOnly = [{ label: "More", type: "submenu", submenu: [{ label: "Find" }] }] as ContextMenuItem[];
        const more = buildPaneContextMenu(agentBlock, opts({ tail: tailOnly, omit: new Set<PaneMenuSection>(["clipboard", "split", "magnify", "close"]) })).at(-1)!;
        expect(more.submenu?.map((item) => item.type === "separator" ? "-" : item.label)).toEqual(["Find"]);
    });

    it("`magnify` drops Minimize to Header, and no separator is left before Close Pane", () => {
        const withMinimize = (omit: PaneMenuSection[]) => shape(buildPaneContextMenu(agentBlock, opts({ onMinimizeToHeader: () => {}, omit: new Set(omit) })));
        expect(withMinimize([])).toEqual(["Copy", "-", "Split", "-", "Minimize to Header", "Close Pane"]);
        expect(withMinimize(["magnify"])).toEqual(["Copy", "-", "Split", "-", "Close Pane"]);
    });

    it("a pane that can't be pinned (no pin rows) still ends with the tail", () => {
        expect(shape(buildPaneContextMenu(agentBlock, opts({ tail, omit: new Set<PaneMenuSection>(["clipboard", "split", "magnify", "close"]) })))).toEqual(["More"]);
    });
});

/** The buttons of the menu's split row. */
const splitActions = (block: Block) => buildPaneContextMenu(block, opts()).find((i) => i.label === "Split")!.actions!;

describe("the split row", () => {
    it("is one row with up, down, left and right, each with a picture", () => {
        const actions = splitActions(termBlock);
        expect(actions.map((a) => a.label)).toEqual(["Split Up", "Split Down", "Split Left", "Split Right"]);
        expect(actions.every((a) => typeof a.art === "function")).toBe(true);
    });
});

// SPEC_SHORTCUTS_PANE_FOR_SPLITS_2026_10_28.md: every split opens a Shortcuts pane, whatever the
// source is. It names the pane it came from and carries nothing else of it (no copied meta, no
// "Always on top" tack, no hue); the tiles take the directory and connection from that pane.
describe("split — a Shortcuts pane, whatever the pane is", () => {
    const AGENT_PICKER_META = { view: "agentsplit", controller: "cmd", "cmd:args": [] as string[] };
    registerPaneTab(
        stubPaneTab("agentsplit", {
            capabilities: { splitBlockDef: () => ({ meta: { ...AGENT_PICKER_META, "cmd:args": [] } }) },
        })
    );
    const sources = {
        tacked: {
            oid: "b9",
            meta: { view: "term", "pane:floating_ontop": true, "frame:hue": 210, "cmd:cwd": "C:/work" },
        },
        agent: {
            oid: "b7",
            meta: { view: "agentsplit", agentId: "lark", "agent:runtime": { model: "opus" }, "agent:sessionid": "sess-1" },
        },
    } as unknown as Record<string, Block>;

    it("every side opens a Shortcuts pane there that names the source and copies none of its meta", async () => {
        const g = (await import("@/app/store/block-layout-actions")) as any;
        const expected: Record<string, [any, "before" | "after"]> = {
            "Split Left": [g.createBlockSplitHorizontally, "before"],
            "Split Right": [g.createBlockSplitHorizontally, "after"],
            "Split Up": [g.createBlockSplitVertically, "before"],
            "Split Down": [g.createBlockSplitVertically, "after"],
        };
        for (const source of Object.values(sources)) {
            for (const [label, [fn, side]] of Object.entries(expected)) {
                splitActions(source)
                    .find((a) => a.label === label)!
                    .click!();
                await Promise.resolve();
                const [blockDef, targetId, position] = fn.mock.calls.at(-1);
                expect([label, blockDef, targetId, position]).toEqual([
                    label,
                    { meta: { view: "shortcuts", "shortcuts:from": source.oid } },
                    source.oid,
                    side,
                ]);
            }
        }
    });
});

describe("buildPaneContextMenu — Paste", () => {
    it("pastes into the pane, then gives it focus for the next keystroke", async () => {
        const { readText } = await import("@/util/clipboard");
        vi.mocked(readText).mockResolvedValue("echo hi");
        const calls: string[] = [];
        const viewModel = {
            paste: vi.fn(() => calls.push("paste")),
            giveFocus: vi.fn(() => {
                calls.push("focus");
                return true;
            }),
        } as unknown as ViewModel;
        const paste = buildPaneContextMenu(termBlock, opts(), viewModel).find((i) => i.label === "Paste")!;
        paste.click!();
        await new Promise((r) => setTimeout(r, 0));
        expect(viewModel.paste).toHaveBeenCalledWith("echo hi");
        expect(calls).toEqual(["paste", "focus"]);
    });

    it("says so when the clipboard has no readable text, instead of pasting nothing silently", async () => {
        const { readText } = await import("@/util/clipboard");
        const { pushNotification } = await import("@/app/store/flash-notifications");
        vi.mocked(pushNotification).mockClear();
        vi.mocked(readText).mockResolvedValue("");
        const viewModel = { paste: vi.fn(), giveFocus: vi.fn(() => true) } as unknown as ViewModel;
        const paste = buildPaneContextMenu(termBlock, opts(), viewModel).find((i) => i.label === "Paste")!;
        paste.click!();
        await new Promise((r) => setTimeout(r, 0));
        expect(viewModel.paste).not.toHaveBeenCalled();
        expect(pushNotification).toHaveBeenCalledWith(expect.objectContaining({ type: "error", message: expect.stringContaining("no readable text") }));
    });

    it("says so when reading the clipboard fails", async () => {
        const { readText } = await import("@/util/clipboard");
        const { pushNotification } = await import("@/app/store/flash-notifications");
        vi.mocked(pushNotification).mockClear();
        vi.mocked(readText).mockRejectedValue(new Error("Failed to open clipboard"));
        const viewModel = { paste: vi.fn(), giveFocus: vi.fn(() => true) } as unknown as ViewModel;
        const paste = buildPaneContextMenu(termBlock, opts(), viewModel).find((i) => i.label === "Paste")!;
        paste.click!();
        await new Promise((r) => setTimeout(r, 0));
        expect(viewModel.paste).not.toHaveBeenCalled();
        expect(pushNotification).toHaveBeenCalledWith(expect.objectContaining({ type: "error", message: "Couldn't paste: Failed to open clipboard" }));
    });
});

describe("buildPaneContextMenu — a view's own Copy", () => {
    const viewWith = (items: ContextMenuItem[]) => ({ getCopyMenuItems: vi.fn(() => items) }) as unknown as ViewModel;
    const media = [{ label: "Copy", click: () => {} }, { label: "Copy path", click: () => {} }] as ContextMenuItem[];

    it("stands in for the plain Copy, which only a text selection enables", () => {
        const menu = buildPaneContextMenu(agentBlock, opts(), viewWith(media));
        expect(shape(menu).slice(0, 2)).toEqual(["Copy", "Copy path"]);
        expect(menu.filter((i) => i.label === "Copy")).toHaveLength(1);
        expect(menu.find((i) => i.label === "Copy")!.enabled).not.toBe(false);
    });

    it("is asked with the pane's selection", () => {
        const view = viewWith(media);
        buildPaneContextMenu(agentBlock, opts(), view);
        expect(view.getCopyMenuItems).toHaveBeenCalledWith("");
    });

    it("an empty answer, or no hook, leaves the plain Copy, disabled with nothing selected", () => {
        for (const view of [viewWith([]), undefined, {} as ViewModel]) {
            const copy = buildPaneContextMenu(agentBlock, opts(), view).find((i) => i.label === "Copy")!;
            expect(copy.enabled).toBe(false);
        }
    });

    it("is left out with the rest of Copy when the menu omits it", () => {
        const menu = buildPaneContextMenu(agentBlock, opts({ omit: new Set<PaneMenuSection>(["copy"]) }), viewWith(media));
        expect(shape(menu)).not.toContain("Copy path");
    });
});
