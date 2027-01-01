// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { ContextMenuItem } from "@/app/components/context-menu";
import { revealInFileManagerLabel } from "@/app/util/file-manager-label";
import { MENU_ICON } from "@/app/util/menu-icons";
import type { EditorViewModel } from "./editor-model";
import { t } from "@/app/i18n/i18n";
import { hostLacks } from "@/util/host-caps";

/** The question asked before something is thrown away. */
export interface ConfirmRequest {
    title: string;
    message: string;
    confirmLabel?: string;
    onConfirm: () => void;
}

/** What a tree menu entry asks the editor view to show; the model does the rest. */
interface TreeMenuActions {
    startNewEntry(parentPath: string, kind: "file" | "dir"): void;
    startRename(path: string): void;
    confirm(request: ConfirmRequest): void;
    copy(text: string): void;
}

type TreeMenuModel = Pick<
    EditorViewModel,
    "treeModel" | "openInTerminal" | "revealInExplorer" | "deleteFile" | "openFile" | "openToTheSide" | "openInNewTab"
>;

/** The right-click menu of the file tree: its background (`path` null), a folder, or a file. */
export function buildTreeContextMenuItems(
    model: TreeMenuModel,
    actions: TreeMenuActions,
    path: string | null,
    isDir: boolean,
): ContextMenuItem[] {
    if (!path) {
        // Background right-click → tree-level actions.
        const homeRoot = model.treeModel.rootsAtom().find((r) => r.isHome)?.path;
        if (!homeRoot) {
            return [{ type: "action", label: t("toolchain.refresh"), icon: MENU_ICON.refresh, onSelect: () => void model.treeModel.refresh() }];
        }
        return [
            { type: "action", label: t("editorTreeMenu.newFile"), icon: MENU_ICON.newFile, onSelect: () => { void model.treeModel.expandFolder(homeRoot); actions.startNewEntry(homeRoot, "file"); } },
            { type: "action", label: t("editorTreeMenu.newFolder"), icon: MENU_ICON.newFolder, onSelect: () => { void model.treeModel.expandFolder(homeRoot); actions.startNewEntry(homeRoot, "dir"); } },
            { type: "separator" },
            { type: "action", label: t("toolchain.refresh"), icon: MENU_ICON.refresh, onSelect: () => void model.treeModel.refresh() },
        ];
    }
    const name = path.split(/[/\\]/).pop() ?? path;
    if (isDir) {
        const isRoot = model.treeModel.rootsAtom().some((r) => r.path === path);
        const items: ContextMenuItem[] = [
            { type: "action", label: t("editorTreeMenu.newFile"), icon: MENU_ICON.newFile, onSelect: () => { void model.treeModel.expandFolder(path); actions.startNewEntry(path, "file"); } },
            { type: "action", label: t("editorTreeMenu.newFolder"), icon: MENU_ICON.newFolder, onSelect: () => { void model.treeModel.expandFolder(path); actions.startNewEntry(path, "dir"); } },
            { type: "separator" },
            { type: "action", label: t("editorTreeMenu.openInTerminal"), icon: MENU_ICON.openTerminal, onSelect: () => void model.openInTerminal(path) },
            ...(hostLacks("nativeDialogs") ? [] : [{ type: "action" as const, label: revealInFileManagerLabel("folder"), icon: MENU_ICON.reveal, onSelect: () => void model.revealInExplorer(path) }]),
            { type: "action", label: t("editorTreeMenu.collapse"), onSelect: () => model.treeModel.collapseFolder(path) },
        ];
        if (!isRoot) {
            items.push({ type: "separator" });
            items.push({ type: "action", label: t("editorTreeMenu.rename"), icon: MENU_ICON.rename, shortcut: "F2", onSelect: () => actions.startRename(path) });
            items.push({
                type: "action",
                label: t("vault.entries.delete"),
                icon: MENU_ICON.delete,
                danger: true,
                onSelect: () => void model.deleteFile(path, true, (proceed) => {
                    actions.confirm({
                        title: t("editorTreeMenu.deleteFolderTitle", { name }),
                        message: t("editorTreeMenu.deleteFolderMessage", { name }),
                        onConfirm: proceed,
                    });
                }),
            });
        }
        return items;
    }
    return [
        { type: "action", label: t("kanban.drawer.open"), icon: MENU_ICON.open, onSelect: () => void model.openFile(path) },
        { type: "action", label: t("editorTreeMenu.openSide"), icon: MENU_ICON.open, onSelect: () => void model.openToTheSide(path) },
        { type: "action", label: t("editorTreeMenu.openNewTab"), icon: MENU_ICON.open, onSelect: () => void model.openInNewTab(path) },
        { type: "separator" },
        { type: "action", label: t("editorTreeMenu.copyPath"), icon: MENU_ICON.copy, onSelect: () => void actions.copy(path) },
        { type: "action", label: t("editorTreeMenu.copyRelative"), icon: MENU_ICON.copy, onSelect: () => {
            const root = model.treeModel.rootsAtom().find((r) => path === r.path || path.startsWith(r.path + "/") || path.startsWith(r.path + "\\"));
            const rel = root ? path.slice(root.path.length).replace(/^[/\\]/, "") : path;
            void actions.copy(rel);
        }},
        ...(hostLacks("nativeDialogs")
            ? []
            : [{ type: "separator" as const }, { type: "action" as const, label: revealInFileManagerLabel(), icon: MENU_ICON.reveal, onSelect: () => void model.revealInExplorer(path) }]),
        { type: "separator" },
        { type: "action", label: t("editorTreeMenu.rename"), icon: MENU_ICON.rename, shortcut: "F2", onSelect: () => actions.startRename(path) },
        {
            type: "action",
            label: t("vault.entries.delete"),
            icon: MENU_ICON.delete,
            danger: true,
            onSelect: () => void model.deleteFile(path, false, (proceed) => {
                actions.confirm({
                    title: t("editorTreeMenu.deleteFileTitle", { name }),
                    message: t("editorTreeMenu.deleteFileMessage", { name }),
                    onConfirm: proceed,
                });
            }),
        },
    ];
}
