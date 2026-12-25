// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * showCopyContextMenu — the shared "Copy <thing>" menu for `user-select: none`
 * rows (Swarm sub-rows, Drone nodes). Goes through the real ContextMenuModel;
 * only the native bridge (`getApi().showContextMenu`) and the clipboard are
 * mocked.
 */

import { afterEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
    showContextMenu: vi.fn(),
    writeText: vi.fn(() => Promise.resolve()),
    readText: vi.fn(() => Promise.resolve("")),
    readAttachments: vi.fn(() => Promise.resolve({ text: "", paths: [] as string[] })),
}));

vi.mock("@/util/clipboard", () => ({
    writeText: mocks.writeText,
    readText: () => mocks.readText(),
    readAttachments: () => mocks.readAttachments(),
}));
vi.mock("@/app/store/global", () => ({
    openLink: vi.fn(),
    getApi: () => ({ showContextMenu: mocks.showContextMenu }),
    atoms: { workspace: () => ({ oid: "ws1" }) },
}));

import { ContextMenuModel, showCopyContextMenu, showTextInputContextMenu } from "./contextmenu";

afterEach(() => vi.clearAllMocks());

function rightClick(): MouseEvent {
    return new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 10, clientY: 20 });
}

function shownLabels(): string[] {
    return mocks.showContextMenu.mock.calls.at(-1)![1].map((i: { label: string }) => i.label);
}

describe("showCopyContextMenu", () => {
    it("shows one item per entry, claims the event, and copies the entry's value on click", () => {
        const e = rightClick();
        const stop = vi.spyOn(e, "stopPropagation");
        const shown = showCopyContextMenu(
            [
                { label: "Copy a", value: "AAA" },
                { label: "Copy b", value: "BBB" },
            ],
            e
        );
        expect(shown).toBe(true);
        expect(e.defaultPrevented).toBe(true);
        expect(stop).toHaveBeenCalled();
        expect(shownLabels()).toEqual(["Copy a", "Copy b"]);
        expect(mocks.showContextMenu.mock.calls[0][2]).toEqual({ x: 10, y: 20 });

        const items = mocks.showContextMenu.mock.calls[0][1] as { label: string; id: string }[];
        ContextMenuModel.handleContextMenuClick(items[1].id);
        expect(mocks.writeText).toHaveBeenCalledExactlyOnceWith("BBB");
    });

    it("draws the Copy icon on every row (SPEC_CONTEXT_MENU_ICONS_2026_10_25.md D5)", () => {
        showCopyContextMenu([{ label: "Copy a", value: "AAA" }, { label: "Copy b", value: "BBB" }], rightClick());
        const items = mocks.showContextMenu.mock.calls[0][1] as { icon?: string }[];
        expect(items.map((i) => i.icon)).toEqual(["copy", "copy"]);
    });

    it("drops entries with an empty or missing value", () => {
        showCopyContextMenu(
            [
                { label: "Copy a", value: "AAA" },
                { label: "Copy empty", value: "" },
                { label: "Copy null", value: null },
                { label: "Copy undefined", value: undefined },
            ],
            rightClick()
        );
        expect(shownLabels()).toEqual(["Copy a"]);
    });

    it("does NOT consume the event when there is nothing to copy, so the pane menu still gets it", () => {
        const e = rightClick();
        const stop = vi.spyOn(e, "stopPropagation");
        expect(showCopyContextMenu([{ label: "Copy a", value: "" }], e)).toBe(false);
        expect(showCopyContextMenu([], e)).toBe(false);
        expect(e.defaultPrevented).toBe(false);
        expect(stop).not.toHaveBeenCalled();
        expect(mocks.showContextMenu).not.toHaveBeenCalled();
    });
});

describe("showTextInputContextMenu", () => {
    const clickItem = (label: string) => {
        const items = mocks.showContextMenu.mock.calls.at(-1)![1] as { label: string; id: string }[];
        ContextMenuModel.handleContextMenuClick(items.find((i) => i.label === label)!.id);
    };

    it("Paste inserts the clipboard text at the selection of the input that had focus", async () => {
        const ta = document.createElement("textarea");
        document.body.appendChild(ta);
        ta.value = "abcd";
        ta.focus();
        ta.setSelectionRange(2, 2);
        // The menu reads the clipboard once to offer "Open Clipboard URL" too.
        mocks.readText.mockResolvedValue("XY");
        await showTextInputContextMenu(rightClick());
        expect(shownLabels()).toContain("Paste");
        // Clicking a menu row can move focus away; the paste still lands.
        ta.blur();
        clickItem("Paste");
        await vi.waitFor(() => expect(ta.value).toBe("abXYcd"));
        mocks.readText.mockResolvedValue("");
        ta.remove();
    });

    it("Paste with onPasteAttachments inserts the text and hands over the clipboard's paths", async () => {
        const ta = document.createElement("textarea");
        document.body.appendChild(ta);
        ta.value = "";
        ta.focus();
        mocks.readAttachments.mockResolvedValueOnce({ text: "see", paths: ["C:/tmp/clipboard-1.png"] });
        const onPasteAttachments = vi.fn();
        await showTextInputContextMenu(rightClick(), undefined, { onPasteAttachments });
        clickItem("Paste");
        await vi.waitFor(() => expect(onPasteAttachments).toHaveBeenCalledWith(["C:/tmp/clipboard-1.png"]));
        expect(ta.value).toBe("see");
        ta.remove();
    });

    it("draws Cut, Copy and Paste with their icons, and the clipboard URL with the open icon", async () => {
        const ta = document.createElement("textarea");
        document.body.appendChild(ta);
        ta.value = "hello world";
        ta.focus();
        ta.setSelectionRange(0, 5);
        mocks.readText.mockResolvedValue("https://example.com/x");
        await showTextInputContextMenu(rightClick());
        const items = mocks.showContextMenu.mock.calls.at(-1)![1] as { label?: string; icon?: string }[];
        const iconOf = (label: string) => items.find((i) => i.label?.startsWith(label))?.icon;
        expect(iconOf("Cut")).toBe("scissors");
        expect(iconOf("Copy")).toBe("copy");
        expect(iconOf("Paste")).toBe("paste");
        expect(iconOf("Open Clipboard URL")).toBe("arrow-up-right-from-square");
        mocks.readText.mockResolvedValue("");
        ta.remove();
    });

    it("Copy writes the input's selected text", async () => {
        const ta = document.createElement("textarea");
        document.body.appendChild(ta);
        ta.value = "hello world";
        ta.focus();
        ta.setSelectionRange(0, 5);
        await showTextInputContextMenu(rightClick());
        clickItem("Copy");
        expect(mocks.writeText).toHaveBeenCalledWith("hello");
        ta.remove();
    });
});

describe("a row of actions", () => {
    it("is listed as a plain row for each action, and each runs its own pick", () => {
        const left = vi.fn();
        ContextMenuModel.showContextMenu(
            [{ label: "Split", actions: [{ label: "Split Left", icon: "table-columns", shortcut: "Ctrl+L", click: left }, { label: "Split Up" }] }],
            rightClick()
        );
        const shown = mocks.showContextMenu.mock.calls.at(-1)![1] as { label: string; icon?: string; sublabel?: string; id: string }[];
        expect(shown.map((i) => [i.label, i.icon, i.sublabel])).toEqual([
            ["Split Left", "table-columns", "Ctrl+L"],
            ["Split Up", undefined, undefined],
        ]);
        ContextMenuModel.handleContextMenuClick(shown[0].id);
        expect(left).toHaveBeenCalledOnce();
    });
});
