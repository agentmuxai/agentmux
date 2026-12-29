// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import { isGlobalKey } from "@/app/keybindings";
import type { FsEntry } from "@/types/rpc/FsEntry";
import { getPlatform, setPlatform } from "@/util/platformutil";
import { ROW_HEIGHT, TILE_H } from "./files-rows";
import { isMod, useFilesKeys } from "./files-view-keys";
import type { Selection } from "./files-selection";

function makeEntry(name: string, is_dir = false): FsEntry {
    return {
        name,
        is_dir,
        is_symlink: false,
        hidden: false,
        readonly: false,
        size: is_dir ? undefined : 100,
        mtime: 1000,
    };
}

describe("files-view-keys", () => {
    let orderList: string[];
    let selectionState: Selection;
    let selectedEntriesList: FsEntry[];
    let gridActive: boolean;
    let gridColsCount: number;
    let renamingActive: boolean;
    let editingPathActive: boolean;
    let filterText: string;
    let listElement: HTMLElement | null;
    let columnsActive: boolean;
    let treeActive: boolean;
    let typeaheadActiveFlag: boolean;

    let colsArrowMock: ReturnType<typeof vi.fn>;
    let treeArrowMock: ReturnType<typeof vi.fn>;
    let openEntryMock: ReturnType<typeof vi.fn>;
    let openFilterMock: ReturnType<typeof vi.fn>;
    let closeFilterMock: ReturnType<typeof vi.fn>;
    let goBackMock: ReturnType<typeof vi.fn>;
    let togglePreviewMock: ReturnType<typeof vi.fn>;
    let revealMock: ReturnType<typeof vi.fn>;
    let typeaheadNextMock: ReturnType<typeof vi.fn>;
    let runFilesCommandMock: Mock<(cmd: string) => boolean>;

    beforeEach(() => {
        orderList = ["file1.txt", "file2.txt", "file3.txt", "file4.txt", "file5.txt", "file6.txt"];
        selectionState = { names: new Set(["file1.txt"]), focus: "file1.txt", anchor: "file1.txt" };
        selectedEntriesList = [makeEntry("file1.txt")];
        gridActive = false;
        gridColsCount = 3;
        renamingActive = false;
        editingPathActive = false;
        filterText = "";
        listElement = document.createElement("div");
        columnsActive = false;
        treeActive = false;
        typeaheadActiveFlag = false;

        colsArrowMock = vi.fn();
        treeArrowMock = vi.fn();
        openEntryMock = vi.fn();
        openFilterMock = vi.fn();
        closeFilterMock = vi.fn();
        goBackMock = vi.fn();
        togglePreviewMock = vi.fn();
        revealMock = vi.fn();
        typeaheadNextMock = vi.fn();
        runFilesCommandMock = vi.fn((_cmd: string) => false);
    });

    function setupKeys() {
        const model = {
            renaming: () => renamingActive,
            selection: () => selectionState,
            setSelection: (s: Selection) => {
                selectionState = s;
            },
            columnsOn: () => columnsActive,
            cols: { arrow: colsArrowMock },
            treeOn: () => treeActive,
            treeArrow: treeArrowMock,
            selectedEntries: () => selectedEntriesList,
            goBack: goBackMock,
            filter: () => filterText,
            togglePreview: togglePreviewMock,
        };

        const fv = {
            model: model as any,
            refs: { list: listElement } as any,
            editingPath: () => editingPathActive,
            typeahead: {
                active: () => typeaheadActiveFlag,
                next: typeaheadNextMock,
            },
            openFilter: openFilterMock,
            closeFilter: closeFilterMock,
        } as any;

        const win = {
            order: () => orderList,
            grid: () => gridActive,
            gridCols: () => gridColsCount,
            reveal: revealMock,
        } as any;

        const opening = {
            openEntry: openEntryMock,
        } as any;

        return useFilesKeys(fv, win, opening, runFilesCommandMock);
    }

    function makeEvent(init: Partial<KeyboardEvent> & { key: string }): KeyboardEvent {
        const target = init.target ?? document.createElement("div");
        return {
            key: init.key,
            ctrlKey: !!init.ctrlKey,
            metaKey: !!init.metaKey,
            shiftKey: !!init.shiftKey,
            altKey: !!init.altKey,
            defaultPrevented: !!init.defaultPrevented,
            target,
            preventDefault: vi.fn(),
            stopPropagation: vi.fn(),
            ...init,
        } as unknown as KeyboardEvent;
    }

    describe("onKeyDown", () => {
        it("moves by 1 row on ArrowDown and ArrowUp in list view", () => {
            const keys = setupKeys();

            const downEvent = makeEvent({ key: "ArrowDown" });
            keys.onKeyDown(downEvent);
            expect(selectionState.focus).toBe("file2.txt");
            expect(downEvent.preventDefault).toHaveBeenCalled();
            expect(downEvent.stopPropagation).toHaveBeenCalled();

            const upEvent = makeEvent({ key: "ArrowUp" });
            keys.onKeyDown(upEvent);
            expect(selectionState.focus).toBe("file1.txt");
        });

        it("moves by gridCols on ArrowDown and ArrowUp in grid view", () => {
            gridActive = true;
            gridColsCount = 3;
            const keys = setupKeys();

            const downEvent = makeEvent({ key: "ArrowDown" });
            keys.onKeyDown(downEvent);
            expect(selectionState.focus).toBe("file4.txt");

            const upEvent = makeEvent({ key: "ArrowUp" });
            keys.onKeyDown(upEvent);
            expect(selectionState.focus).toBe("file1.txt");
        });

        it("moves horizontally by 1 in grid view on ArrowRight and ArrowLeft", () => {
            gridActive = true;
            const keys = setupKeys();

            const rightEvent = makeEvent({ key: "ArrowRight" });
            keys.onKeyDown(rightEvent);
            expect(selectionState.focus).toBe("file2.txt");

            const leftEvent = makeEvent({ key: "ArrowLeft" });
            keys.onKeyDown(leftEvent);
            expect(selectionState.focus).toBe("file1.txt");
        });

        it("does not step horizontally in grid view if Alt is pressed", () => {
            gridActive = true;
            const keys = setupKeys();

            const altRight = makeEvent({ key: "ArrowRight", altKey: true });
            keys.onKeyDown(altRight);
            expect(selectionState.focus).toBe("file1.txt");
            expect(altRight.preventDefault).not.toHaveBeenCalled();
        });

        it("computes page size from list clientHeight or falls back to 400px default", () => {
            orderList = Array.from({ length: 30 }, (_, i) => `file${i + 1}.txt`);
            listElement = null; // no list element
            const keys = setupKeys();

            // Expected list page = Math.max(1, Math.floor(400 / ROW_HEIGHT) - 2) = Math.floor(400 / 24) - 2 = 14
            const expectedListPage = Math.max(1, Math.floor(400 / ROW_HEIGHT) - 2);
            const pageDown = makeEvent({ key: "PageDown" });
            keys.onKeyDown(pageDown);
            expect(selectionState.focus).toBe(orderList[expectedListPage]);

            // Grid mode with clientHeight null (fallback to 400px):
            // Math.max(1, Math.floor(400 / TILE_H) - 1) * gridCols = (3 - 1) * 3 = 6
            gridActive = true;
            gridColsCount = 3;
            selectionState = { names: new Set(["file1.txt"]), focus: "file1.txt", anchor: "file1.txt" };
            const expectedGridPage = Math.max(1, Math.floor(400 / TILE_H) - 1) * 3;
            const gridPageDown = makeEvent({ key: "PageDown" });
            keys.onKeyDown(gridPageDown);
            expect(selectionState.focus).toBe(orderList[expectedGridPage]);

            // Grid mode with custom clientHeight:
            listElement = document.createElement("div");
            Object.defineProperty(listElement, "clientHeight", { value: 800, configurable: true });
            const keysWithHeight = setupKeys();
            selectionState = { names: new Set(["file1.txt"]), focus: "file1.txt", anchor: "file1.txt" };
            // Math.max(1, Math.floor(800 / 132) - 1) * 3 = (6 - 1) * 3 = 15
            const customGridPage = Math.max(1, Math.floor(800 / TILE_H) - 1) * 3;
            keysWithHeight.onKeyDown(makeEvent({ key: "PageDown" }));
            expect(selectionState.focus).toBe(orderList[customGridPage]);
            expect(customGridPage).not.toBe(expectedGridPage);
        });

        it("clamps page size to at least 1 when clientHeight is very small", () => {
            listElement = document.createElement("div");
            Object.defineProperty(listElement, "clientHeight", { value: 10, configurable: true });
            const keys = setupKeys();

            const pageDown = makeEvent({ key: "PageDown" });
            keys.onKeyDown(pageDown);
            expect(selectionState.focus).toBe("file2.txt");
        });

        it("jumps to first item on Home and last item on End", () => {
            selectionState = { names: new Set(["file3.txt"]), focus: "file3.txt", anchor: "file3.txt" };
            const keys = setupKeys();

            const homeEvent = makeEvent({ key: "Home" });
            keys.onKeyDown(homeEvent);
            expect(selectionState.focus).toBe("file1.txt");

            const endEvent = makeEvent({ key: "End" });
            keys.onKeyDown(endEvent);
            expect(selectionState.focus).toBe("file6.txt");
        });

        it("opens single entry on Enter, including single directory", () => {
            const keys = setupKeys();

            const enterEvent = makeEvent({ key: "Enter" });
            keys.onKeyDown(enterEvent);
            expect(openEntryMock).toHaveBeenCalledWith(selectedEntriesList[0]);

            // Single folder
            openEntryMock.mockClear();
            const folderEntry = makeEntry("my-folder", true);
            selectedEntriesList = [folderEntry];
            keys.onKeyDown(makeEvent({ key: "Enter" }));
            expect(openEntryMock).toHaveBeenCalledWith(folderEntry);
        });

        it("opens only files and filters out directories when several entries are selected", () => {
            const file1 = makeEntry("file1.txt", false);
            const dir1 = makeEntry("docs", true);
            const file2 = makeEntry("file2.txt", false);
            selectedEntriesList = [file1, dir1, file2];
            const keys = setupKeys();

            keys.onKeyDown(makeEvent({ key: "Enter" }));
            expect(openEntryMock).toHaveBeenCalledTimes(2);
            expect(openEntryMock.mock.calls[0][0]).toEqual(file1);
            expect(openEntryMock.mock.calls[1][0]).toEqual(file2);
            expect(openEntryMock.mock.calls.some(([arg]) => arg === dir1)).toBe(false);
        });

        it("handles Escape by closing filter when filter is active", () => {
            filterText = "active-query";
            const keys = setupKeys();

            const esc = makeEvent({ key: "Escape" });
            keys.onKeyDown(esc);
            expect(closeFilterMock).toHaveBeenCalled();
            expect(esc.preventDefault).toHaveBeenCalled();
        });

        it("does not handle Escape when no filter is active", () => {
            filterText = "";
            const keys = setupKeys();

            const esc = makeEvent({ key: "Escape" });
            keys.onKeyDown(esc);
            expect(closeFilterMock).not.toHaveBeenCalled();
            expect(esc.preventDefault).not.toHaveBeenCalled();
            expect(esc.stopPropagation).not.toHaveBeenCalled();
        });

        it("toggles preview on Space alone when typeahead is inactive", () => {
            const keys = setupKeys();

            const space = makeEvent({ key: " " });
            keys.onKeyDown(space);
            expect(togglePreviewMock).toHaveBeenCalled();
            expect(space.preventDefault).toHaveBeenCalled();
        });

        it("does not toggle preview on Space when typeahead is active", () => {
            typeaheadActiveFlag = true;
            const keys = setupKeys();

            const space = makeEvent({ key: " " });
            keys.onKeyDown(space);
            expect(togglePreviewMock).not.toHaveBeenCalled();
        });

        it("toggles focused item selection on Space with Mod key", () => {
            selectionState = { names: new Set(["file1.txt"]), focus: "file1.txt", anchor: "file1.txt" };
            const keys = setupKeys();

            const modSpace = makeEvent({ key: " ", ctrlKey: true, metaKey: true });
            keys.onKeyDown(modSpace);
            expect(selectionState.names.has("file1.txt")).toBe(false);
            expect(togglePreviewMock).not.toHaveBeenCalled();
            expect(modSpace.preventDefault).toHaveBeenCalled();
        });

        it("ignores Enter and Space when pressed inside a notice button", () => {
            const notice = document.createElement("div");
            notice.className = "files-notice";
            const button = document.createElement("button");
            notice.appendChild(button);

            const keys = setupKeys();

            const enterNotice = makeEvent({ key: "Enter", target: button });
            keys.onKeyDown(enterNotice);
            expect(openEntryMock).not.toHaveBeenCalled();
            expect(enterNotice.preventDefault).not.toHaveBeenCalled();

            const spaceNotice = makeEvent({ key: " ", target: button });
            keys.onKeyDown(spaceNotice);
            expect(togglePreviewMock).not.toHaveBeenCalled();
            expect(spaceNotice.preventDefault).not.toHaveBeenCalled();
        });

        it("does nothing when renaming or editing path", () => {
            renamingActive = true;
            const keys = setupKeys();

            const down = makeEvent({ key: "ArrowDown" });
            keys.onKeyDown(down);
            expect(selectionState.focus).toBe("file1.txt");
            expect(down.preventDefault).not.toHaveBeenCalled();

            renamingActive = false;
            editingPathActive = true;
            keys.onKeyDown(down);
            expect(selectionState.focus).toBe("file1.txt");
            expect(down.preventDefault).not.toHaveBeenCalled();
        });

        it("navigates columns or trees when their modes are enabled", () => {
            columnsActive = true;
            const keys = setupKeys();

            keys.onKeyDown(makeEvent({ key: "ArrowRight" }));
            expect(colsArrowMock).toHaveBeenCalledWith("right");

            keys.onKeyDown(makeEvent({ key: "ArrowLeft" }));
            expect(colsArrowMock).toHaveBeenCalledWith("left");

            columnsActive = false;
            treeActive = true;
            keys.onKeyDown(makeEvent({ key: "ArrowRight" }));
            expect(treeArrowMock).toHaveBeenCalledWith("right");

            keys.onKeyDown(makeEvent({ key: "ArrowLeft" }));
            expect(treeArrowMock).toHaveBeenCalledWith("left");
        });

        it("handles Backspace and / keys", () => {
            const keys = setupKeys();

            keys.onKeyDown(makeEvent({ key: "Backspace" }));
            expect(goBackMock).toHaveBeenCalled();

            keys.onKeyDown(makeEvent({ key: "/" }));
            expect(openFilterMock).toHaveBeenCalled();
        });

        it("performs typeahead jumping on single character keys", () => {
            typeaheadNextMock.mockReturnValue("file4.txt");
            const keys = setupKeys();

            const keyEvent = makeEvent({ key: "f" });
            keys.onKeyDown(keyEvent);
            expect(typeaheadNextMock).toHaveBeenCalledWith("f", orderList, "file1.txt");
            expect(selectionState.focus).toBe("file4.txt");
            expect(revealMock).toHaveBeenCalledWith(3);
            expect(keyEvent.preventDefault).toHaveBeenCalled();
        });

        it("does not handle unhandled keys and does not prevent default", () => {
            const keys = setupKeys();

            const tab = makeEvent({ key: "Tab" });
            keys.onKeyDown(tab);
            expect(tab.preventDefault).not.toHaveBeenCalled();
            expect(tab.stopPropagation).not.toHaveBeenCalled();
        });

        it("handles selection modification with Shift and Mod keys on arrow navigation", () => {
            const keys = setupKeys();

            // 1. Shift alone extends the selection from anchor
            selectionState = { names: new Set(["file1.txt"]), focus: "file1.txt", anchor: "file1.txt" };
            const shiftDown = makeEvent({ key: "ArrowDown", shiftKey: true });
            keys.onKeyDown(shiftDown);
            expect(selectionState.focus).toBe("file2.txt");
            expect(selectionState.anchor).toBe("file1.txt");
            expect(selectionState.names).toEqual(new Set(["file1.txt", "file2.txt"]));

            // 2. Modifier alone (Ctrl on Windows/Linux, Cmd on Mac): only focus moves, selection stays
            const isMac = getPlatform() === "darwin";
            selectionState = { names: new Set(["file1.txt"]), focus: "file1.txt", anchor: "file1.txt" };
            const modDown = makeEvent({ key: "ArrowDown", metaKey: isMac, ctrlKey: !isMac });
            keys.onKeyDown(modDown);
            expect(selectionState.focus).toBe("file2.txt");
            expect(selectionState.anchor).toBe("file1.txt");
            expect(selectionState.names).toEqual(new Set(["file1.txt"]));

            // 3. Both Shift and Modifier: extends the selection
            selectionState = { names: new Set(["file1.txt"]), focus: "file1.txt", anchor: "file1.txt" };
            const bothDown = makeEvent({ key: "ArrowDown", shiftKey: true, metaKey: isMac, ctrlKey: !isMac });
            keys.onKeyDown(bothDown);
            expect(selectionState.focus).toBe("file2.txt");
            expect(selectionState.anchor).toBe("file1.txt");
            expect(selectionState.names).toEqual(new Set(["file1.txt", "file2.txt"]));
        });

        it("handles pane command key in onKeyDown (F5) according to runFilesCommand decision", () => {
            // When runFilesCommand answers true: marks handled, prevents default & stops propagation
            runFilesCommandMock.mockReturnValue(true);
            const keys = setupKeys();
            const f5True = makeEvent({ key: "F5" });
            keys.onKeyDown(f5True);
            expect(runFilesCommandMock).toHaveBeenCalledWith("files:refresh");
            expect(f5True.preventDefault).toHaveBeenCalled();
            expect(f5True.stopPropagation).toHaveBeenCalled();

            // When runFilesCommand answers false: not handled, does not prevent default
            runFilesCommandMock.mockReset();
            runFilesCommandMock.mockReturnValue(false);
            const f5False = makeEvent({ key: "F5" });
            keys.onKeyDown(f5False);
            expect(runFilesCommandMock).toHaveBeenCalledWith("files:refresh");
            expect(f5False.preventDefault).not.toHaveBeenCalled();
            expect(f5False.stopPropagation).not.toHaveBeenCalled();
        });

        it("leaves global shortcuts with a modifier alone for Ctrl, Cmd and Alt each", () => {
            const keys = setupKeys();
            const origPlatform = getPlatform();

            try {
                // Ctrl: pane:focus:up (ctrl+shift+ArrowUp on both Mac and Windows/Linux)
                // The list's own ArrowUp is skipped because the global shortcut wins (⌃⇧↑)
                const ctrlShiftUp = makeEvent({ key: "ArrowUp", ctrlKey: true, shiftKey: true });
                expect(isGlobalKey(ctrlShiftUp)).toBe(true);
                keys.onKeyDown(ctrlShiftUp);
                expect(ctrlShiftUp.preventDefault).not.toHaveBeenCalled();
                expect(ctrlShiftUp.stopPropagation).not.toHaveBeenCalled();

                // Cmd: tab:moveLeft (meta+shift+PageUp on macOS)
                // The list's own PageUp is skipped because the global shortcut wins
                setPlatform("darwin");
                const metaShiftPageUp = makeEvent({ key: "PageUp", metaKey: true, shiftKey: true });
                expect(isGlobalKey(metaShiftPageUp)).toBe(true);
                keys.onKeyDown(metaShiftPageUp);
                expect(metaShiftPageUp.preventDefault).not.toHaveBeenCalled();
                expect(metaShiftPageUp.stopPropagation).not.toHaveBeenCalled();

                // Alt: pane:resize:up (alt+shift+ArrowUp on other/Windows/Linux)
                // The list's own ArrowUp is skipped because the global shortcut wins
                setPlatform("win32");
                const altShiftUp = makeEvent({ key: "ArrowUp", altKey: true, shiftKey: true });
                expect(isGlobalKey(altShiftUp)).toBe(true);
                keys.onKeyDown(altShiftUp);
                expect(altShiftUp.preventDefault).not.toHaveBeenCalled();
                expect(altShiftUp.stopPropagation).not.toHaveBeenCalled();
            } finally {
                setPlatform(origPlatform);
            }
        });
    });

    describe("onPaneKeyDown", () => {
        it("runs command from a plain target when runFilesCommand succeeds", () => {
            runFilesCommandMock.mockReturnValue(true);
            const outsideTarget = document.createElement("div");
            listElement = document.createElement("div");
            const keys = setupKeys();

            const evt = makeEvent({ key: "F5", target: outsideTarget });
            keys.onPaneKeyDown(evt);

            expect(runFilesCommandMock).toHaveBeenCalledWith("files:refresh");
            expect(evt.preventDefault).toHaveBeenCalled();
            expect(evt.stopPropagation).toHaveBeenCalled();
        });

        it("does not run when defaultPrevented alone", () => {
            runFilesCommandMock.mockReturnValue(true);
            const outsideTarget = document.createElement("div");
            listElement = document.createElement("div");
            const keys = setupKeys();

            const prevented = makeEvent({ key: "F5", defaultPrevented: true, target: outsideTarget });
            keys.onPaneKeyDown(prevented);
            expect(runFilesCommandMock).not.toHaveBeenCalled();
            expect(prevented.preventDefault).not.toHaveBeenCalled();
        });

        it("does not run when renaming alone", () => {
            runFilesCommandMock.mockReturnValue(true);
            renamingActive = true;
            const outsideTarget = document.createElement("div");
            listElement = document.createElement("div");
            const keys = setupKeys();

            const renamingEvent = makeEvent({ key: "F5", target: outsideTarget });
            keys.onPaneKeyDown(renamingEvent);
            expect(runFilesCommandMock).not.toHaveBeenCalled();
            expect(renamingEvent.preventDefault).not.toHaveBeenCalled();
        });

        it("does not run when editingPath alone", () => {
            runFilesCommandMock.mockReturnValue(true);
            editingPathActive = true;
            const outsideTarget = document.createElement("div");
            listElement = document.createElement("div");
            const keys = setupKeys();

            const editingPathEvent = makeEvent({ key: "F5", target: outsideTarget });
            keys.onPaneKeyDown(editingPathEvent);
            expect(runFilesCommandMock).not.toHaveBeenCalled();
            expect(editingPathEvent.preventDefault).not.toHaveBeenCalled();
        });

        it("does not run when target is an editable input alone", () => {
            runFilesCommandMock.mockReturnValue(true);
            listElement = document.createElement("div");
            const keys = setupKeys();

            const input = document.createElement("input");
            const inputEvent = makeEvent({ key: "F5", target: input });
            keys.onPaneKeyDown(inputEvent);
            expect(runFilesCommandMock).not.toHaveBeenCalled();
            expect(inputEvent.preventDefault).not.toHaveBeenCalled();
        });

        it("does not run when target is inside the list container alone", () => {
            runFilesCommandMock.mockReturnValue(true);
            const child = document.createElement("span");
            listElement = document.createElement("div");
            listElement.appendChild(child);
            const keys = setupKeys();

            const childEvent = makeEvent({ key: "F5", target: child });
            keys.onPaneKeyDown(childEvent);
            expect(runFilesCommandMock).not.toHaveBeenCalled();
            expect(childEvent.preventDefault).not.toHaveBeenCalled();
        });

        it("does not prevent default or stop propagation if runFilesCommand returns false", () => {
            runFilesCommandMock.mockReturnValue(false);
            const outsideTarget = document.createElement("div");
            listElement = document.createElement("div");
            const keys = setupKeys();

            const evt = makeEvent({ key: "F5", target: outsideTarget });
            keys.onPaneKeyDown(evt);

            expect(runFilesCommandMock).toHaveBeenCalledWith("files:refresh");
            expect(evt.preventDefault).not.toHaveBeenCalled();
            expect(evt.stopPropagation).not.toHaveBeenCalled();
        });
    });

    describe("isMod helper", () => {
        it("counts metaKey and ignores ctrlKey on macOS", () => {
            const origPlatform = getPlatform();
            try {
                setPlatform("darwin");
                expect(isMod({ metaKey: true, ctrlKey: false } as KeyboardEvent)).toBe(true);
                expect(isMod({ metaKey: false, ctrlKey: true } as KeyboardEvent)).toBe(false);
                expect(isMod({ metaKey: false, ctrlKey: false } as KeyboardEvent)).toBe(false);
                expect(isMod({ metaKey: true, ctrlKey: true } as KeyboardEvent)).toBe(true);
            } finally {
                setPlatform(origPlatform);
            }
        });

        it("counts ctrlKey and ignores metaKey on Windows and Linux", () => {
            const origPlatform = getPlatform();
            try {
                setPlatform("win32");
                expect(isMod({ metaKey: false, ctrlKey: true } as KeyboardEvent)).toBe(true);
                expect(isMod({ metaKey: true, ctrlKey: false } as KeyboardEvent)).toBe(false);
                expect(isMod({ metaKey: false, ctrlKey: false } as KeyboardEvent)).toBe(false);
                expect(isMod({ metaKey: true, ctrlKey: true } as KeyboardEvent)).toBe(true);

                setPlatform("linux");
                expect(isMod({ metaKey: false, ctrlKey: true } as KeyboardEvent)).toBe(true);
                expect(isMod({ metaKey: true, ctrlKey: false } as KeyboardEvent)).toBe(false);
            } finally {
                setPlatform(origPlatform);
            }
        });
    });
});
