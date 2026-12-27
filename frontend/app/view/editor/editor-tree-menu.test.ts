// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";
import { buildTreeContextMenuItems } from "./editor-tree-menu";
import { revealInFileManagerLabel } from "@/app/util/file-manager-label";
import { MENU_ICON } from "@/app/util/menu-icons";
import type { ContextMenuItem } from "@/app/components/context-menu";

describe("buildTreeContextMenuItems", () => {
    let model: any;
    let actions: any;
    let roots: Array<{ path: string; isHome?: boolean }>;

    beforeEach(() => {
        roots = [
            { path: "/home/user/project", isHome: true },
            { path: "/other/workspace" },
        ];
        model = {
            treeModel: {
                rootsAtom: () => roots,
                refresh: vi.fn(),
                expandFolder: vi.fn(),
                collapseFolder: vi.fn(),
            },
            openInTerminal: vi.fn(),
            revealInExplorer: vi.fn(),
            deleteFile: vi.fn(),
            openFile: vi.fn(),
            openToTheSide: vi.fn(),
            openInNewTab: vi.fn(),
        };
        actions = {
            startNewEntry: vi.fn(),
            startRename: vi.fn(),
            confirm: vi.fn(),
            copy: vi.fn(),
        };
        // Provide nativeDialogs capability by default so reveal action is present
        (window as any).api = {
            getHostCaps: () => ({ nativeDialogs: true }),
        };
    });

    describe("background click (path null)", () => {
        it("returns only refresh action when no home root is present", () => {
            roots = [{ path: "/some/path", isHome: false }];
            const items = buildTreeContextMenuItems(model, actions, null, false);
            expect(items).toHaveLength(1);
            expect(items[0]).toMatchObject({ type: "action", label: "Refresh" });

            (items[0] as any).onSelect();
            expect(model.treeModel.refresh).toHaveBeenCalledOnce();
        });

        it("returns newFile, newFolder, separator, and refresh when homeRoot exists", () => {
            const items = buildTreeContextMenuItems(model, actions, null, false);
            expect(items).toHaveLength(4);
            expect(items[0]).toMatchObject({ type: "action", label: expect.stringContaining("New File") });
            expect(items[1]).toMatchObject({ type: "action", label: expect.stringContaining("New Folder") });
            expect(items[2]).toEqual({ type: "separator" });
            expect(items[3]).toMatchObject({ type: "action", label: "Refresh" });

            // select new file
            (items[0] as any).onSelect();
            expect(model.treeModel.expandFolder).toHaveBeenCalledWith("/home/user/project");
            expect(actions.startNewEntry).toHaveBeenCalledWith("/home/user/project", "file");

            // select new folder
            (items[1] as any).onSelect();
            expect(model.treeModel.expandFolder).toHaveBeenCalledWith("/home/user/project");
            expect(actions.startNewEntry).toHaveBeenCalledWith("/home/user/project", "dir");

            // select refresh
            (items[3] as any).onSelect();
            expect(model.treeModel.refresh).toHaveBeenCalledOnce();
        });
    });

    describe("folder click (isDir true)", () => {
        it("creates items for a non-root folder including rename and delete", () => {
            const folderPath = "/home/user/project/src";
            const items = buildTreeContextMenuItems(model, actions, folderPath, true);

            // Expect newFile, newFolder, sep, openInTerminal, revealInExplorer, collapse, sep, rename, delete
            expect(items.map((i) => i.type)).toEqual([
                "action", // newFile
                "action", // newFolder
                "separator",
                "action", // openInTerminal
                "action", // revealInExplorer
                "action", // collapse
                "separator",
                "action", // rename
                "action", // delete
            ]);

            // newFile on folder
            (items[0] as any).onSelect();
            expect(model.treeModel.expandFolder).toHaveBeenCalledWith(folderPath);
            expect(actions.startNewEntry).toHaveBeenCalledWith(folderPath, "file");

            // newFolder on folder
            (items[1] as any).onSelect();
            expect(model.treeModel.expandFolder).toHaveBeenCalledWith(folderPath);
            expect(actions.startNewEntry).toHaveBeenCalledWith(folderPath, "dir");

            // openInTerminal
            (items[3] as any).onSelect();
            expect(model.openInTerminal).toHaveBeenCalledWith(folderPath);

            // revealInExplorer
            (items[4] as any).onSelect();
            expect(model.revealInExplorer).toHaveBeenCalledWith(folderPath);

            // collapse
            (items[5] as any).onSelect();
            expect(model.treeModel.collapseFolder).toHaveBeenCalledWith(folderPath);

            // rename
            (items[7] as any).onSelect();
            expect(actions.startRename).toHaveBeenCalledWith(folderPath);

            // delete asks first: confirm is called with request, onConfirm triggers model proceed
            expect(items[8]).toMatchObject({ type: "action", danger: true });
            let deleteCallback: any;
            model.deleteFile.mockImplementation((p: string, isD: boolean, cb: any) => {
                deleteCallback = cb;
            });
            (items[8] as any).onSelect();
            expect(model.deleteFile).toHaveBeenCalledWith(folderPath, true, expect.any(Function));

            const proceedSpy = vi.fn();
            deleteCallback(proceedSpy);
            expect(actions.confirm).toHaveBeenCalledWith({
                title: expect.stringContaining("src"),
                message: expect.stringContaining("src"),
                onConfirm: proceedSpy,
            });
            expect(proceedSpy).not.toHaveBeenCalled();
            actions.confirm.mock.calls[0][0].onConfirm();
            expect(proceedSpy).toHaveBeenCalledOnce();
        });

        it("never includes rename or delete on a root folder", () => {
            const rootPath = "/home/user/project";
            const items = buildTreeContextMenuItems(model, actions, rootPath, true);

            // Verify rename and delete are NOT present
            const labels = items.filter((i) => i.type === "action").map((i: any) => i.label);
            expect(labels).not.toContain("Rename");
            expect(labels).not.toContain("Delete");

            // Root folder has 6 items (newFile, newFolder, sep, terminal, reveal, collapse)
            expect(items).toHaveLength(6);
        });

        it("omits revealInExplorer when host lacks nativeDialogs", () => {
            (window as any).api = { getHostCaps: () => ({ nativeDialogs: false }) };
            const folderPath = "/home/user/project/src";
            const items = buildTreeContextMenuItems(model, actions, folderPath, true);

            const labels = items.filter((i) => i.type === "action").map((i: any) => i.label);
            expect(labels).not.toContain("Reveal in File Manager");
            expect(labels).not.toContain("Show in Explorer");
            expect(labels).not.toContain("Reveal in Finder");
        });
    });

    describe("file click (isDir false)", () => {
        it("creates items for a file and performs file actions with correct paths", () => {
            const filePath = "/home/user/project/src/index.ts";
            const items = buildTreeContextMenuItems(model, actions, filePath, false);

            const actionLabels = items.filter((i) => i.type === "action").map((i: any) => i.label);
            expect(actionLabels).toContainEqual(expect.stringContaining("Open"));
            expect(actionLabels).toContainEqual(expect.stringContaining("Side"));
            expect(actionLabels).toContainEqual(expect.stringContaining("New Tab"));
            expect(actionLabels).toContainEqual(expect.stringContaining("Copy Path"));
            expect(actionLabels).toContainEqual(expect.stringContaining("Copy Relative"));
            expect(actionLabels).toContainEqual(expect.stringContaining("Rename"));
            expect(actionLabels).toContainEqual(expect.stringContaining("Delete"));

            // Open
            const openItem = items.find((i: any) => i.label?.includes("Open") && !i.label?.includes("Side") && !i.label?.includes("Tab")) as any;
            openItem.onSelect();
            expect(model.openFile).toHaveBeenCalledWith(filePath);

            // Open to the side
            const sideItem = items.find((i: any) => i.label?.includes("Side")) as any;
            sideItem.onSelect();
            expect(model.openToTheSide).toHaveBeenCalledWith(filePath);

            // Open in new tab
            const tabItem = items.find((i: any) => i.label?.includes("New Tab")) as any;
            tabItem.onSelect();
            expect(model.openInNewTab).toHaveBeenCalledWith(filePath);

            // Copy Path
            const copyPathItem = items.find((i: any) => i.label?.includes("Copy Path")) as any;
            copyPathItem.onSelect();
            expect(actions.copy).toHaveBeenCalledWith(filePath);

            // Copy Relative Path (inside /home/user/project)
            const copyRelItem = items.find((i: any) => i.label?.includes("Copy Relative")) as any;
            copyRelItem.onSelect();
            expect(actions.copy).toHaveBeenCalledWith("src/index.ts");

            // Reveal in explorer
            const revealItem = items.find((i: any) => i.label === revealInFileManagerLabel()) as any;
            revealItem.onSelect();
            expect(model.revealInExplorer).toHaveBeenCalledWith(filePath);

            // Rename
            const renameItem = items.find((i: any) => i.label?.includes("Rename")) as any;
            renameItem.onSelect();
            expect(actions.startRename).toHaveBeenCalledWith(filePath);

            // Delete asks first
            let deleteCallback: any;
            model.deleteFile.mockImplementation((p: string, isD: boolean, cb: any) => {
                deleteCallback = cb;
            });
            const deleteItem = items.find((i: any) => i.label?.includes("Delete")) as any;
            expect(deleteItem).toMatchObject({ type: "action", danger: true });
            deleteItem.onSelect();
            expect(model.deleteFile).toHaveBeenCalledWith(filePath, false, expect.any(Function));

            const proceedSpy = vi.fn();
            deleteCallback(proceedSpy);
            expect(actions.confirm).toHaveBeenCalledWith({
                title: expect.stringContaining("index.ts"),
                message: expect.stringContaining("index.ts"),
                onConfirm: proceedSpy,
            });
            expect(proceedSpy).not.toHaveBeenCalled();
            actions.confirm.mock.calls[0][0].onConfirm();
            expect(proceedSpy).toHaveBeenCalledOnce();
        });

        it("handles relative path copy with Windows backslash separators and when file matches root exactly or outside root", () => {
            roots = [{ path: "C:\\projects\\app", isHome: true }];
            const filePathWin = "C:\\projects\\app\\components\\button.tsx";
            const items = buildTreeContextMenuItems(model, actions, filePathWin, false);

            const copyRelItem = items.find((i: any) => i.label === "Copy Relative Path") as any;
            copyRelItem.onSelect();
            expect(actions.copy).toHaveBeenCalledWith("components\\button.tsx");

            // Exactly root path
            const itemsExact = buildTreeContextMenuItems(model, actions, "C:\\projects\\app", false);
            const copyRelExact = itemsExact.find((i: any) => i.label?.includes("Copy Relative")) as any;
            copyRelExact.onSelect();
            expect(actions.copy).toHaveBeenCalledWith("");

            // File completely outside all roots
            const itemsOutside = buildTreeContextMenuItems(model, actions, "/var/log/syslog", false);
            const copyRelOutside = itemsOutside.find((i: any) => i.label?.includes("Copy Relative")) as any;
            copyRelOutside.onSelect();
            expect(actions.copy).toHaveBeenCalledWith("/var/log/syslog");
        });

        it("omits revealInExplorer on file when host lacks nativeDialogs", () => {
            (window as any).api = { getHostCaps: () => ({ nativeDialogs: false }) };
            const filePath = "/home/user/project/src/index.ts";
            const items = buildTreeContextMenuItems(model, actions, filePath, false);

            const labels = items.filter((i) => i.type === "action").map((i: any) => i.label);
            expect(labels).not.toContain("Reveal in File Manager");
            expect(labels).not.toContain("Show in Explorer");
            expect(labels).not.toContain("Reveal in Finder");
        });
    });
});
