// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Files pane's right-click menus: a row (or the selection) and the empty space. */

import type { ContextMenuItem } from "@/app/components/context-menu";
import { shortcutFor } from "@/app/keybindings";
import { revealInFileManagerLabel } from "@/app/util/file-manager-label";
import { MENU_ICON } from "@/app/util/menu-icons";
import type { FsEntry } from "@/types/rpc/FsEntry";
import { errorText, type FilesModel } from "./files-model";
import { openInEditor, openTerminalHere, revealInOs } from "./files-open";
import { clipboard } from "./files-ops";
import { isPinned, togglePin, type PlaceRef } from "./files-pins";
import { t } from "@/app/i18n/i18n";
import { hostLacks } from "@/util/host-caps";

// Marked on the item, not read from its label: the label is in the person's language.
const confinedItems = new WeakSet<ContextMenuItem>();
const localItems = new WeakSet<ContextMenuItem>();
const appItems = new WeakSet<ContextMenuItem>();
/** One of the only actions of a pane confined to an agent's workspace folder: it lists, navigates and opens files in the Editor. */
const confined = (item: ContextMenuItem): ContextMenuItem => (confinedItems.add(item), item);
/** Hands its paths to this computer (an app, the file manager) or needs a Trash, so not offered on a host. */
const thisComputer = (item: ContextMenuItem): ContextMenuItem => (localItems.add(item), item);
/** Opens a program on this computer (an app, the file manager), so not offered on a host, nor in AgentMux Web. */
const openedHere = (item: ContextMenuItem): ContextMenuItem => (appItems.add(item), thisComputer(item));

/** On a host, only what works there; in a confined pane, only what it allows. */
const forHost = (model: FilesModel, items: ContextMenuItem[]): ContextMenuItem[] => {
    if (model.root()) return items.filter((i) => i.type !== "action" || confinedItems.has(i));
    // AgentMux Web: they would open on srv's machine, where the person can't see it.
    if (hostLacks("nativeDialogs")) items = items.filter((i) => !appItems.has(i));
    if (!model.connection()) return items;
    return items.filter((i) => i.type !== "action" || !localItems.has(i));
};


/** The menu item that pins a folder to Places, or takes it off. */
const pinItem = (model: FilesModel, path: string): ContextMenuItem => {
    const place: PlaceRef = { path, connection: model.connection() || undefined };
    const pinned = isPinned(place);
    return { type: "action", label: pinned ? t("filesMenus.unpin") : t("filesMenus.pin"), icon: pinned ? MENU_ICON.unpin : MENU_ICON.pin, onSelect: () => togglePin(place) };
};

/** What a row menu calls back into the view for. */
type RowMenuActions = {
    openEntry: (entry: FsEntry) => void;
    openWithDefaultApp: (entry: FsEntry) => void;
    openInNewTab: (dir: string) => void;
    copyPaths: (list: FsEntry[], quiet?: boolean) => void;
    askDeletePermanently: (list: FsEntry[]) => void;
};

export const buildRowMenu = (model: FilesModel, entry: FsEntry, actions: RowMenuActions): ContextMenuItem[] => {
    const { openEntry, openWithDefaultApp, openInNewTab, copyPaths, askDeletePermanently } = actions;
    // More than one row selected: the menu acts on the selection, as the topmost rows of it (a folder and the rows opened in it
    // are the folder), which may be a single one.
    const many = model.selectedEntries().length > 1;
    const list = model.topmostSelected();
    const count = list.length;
    const path = model.pathOf(entry.name);
    const fail = (err: unknown) => model.setStatus({ text: errorText(err), tone: "error" });
    const items: ContextMenuItem[] = [confined({ type: "action", label: t("kanban.drawer.open"), icon: entry.is_dir ? MENU_ICON.openFolder : MENU_ICON.open, shortcut: "Enter", onSelect: () => openEntry(entry) })];
    if (entry.is_dir) {
        items.push({ type: "action", label: t("filesMenus.openInNewTab"), icon: MENU_ICON.open, shortcut: shortcutFor("files:openInNewTab"), onSelect: () => openInNewTab(path) });
        items.push(pinItem(model, path));
    }
    if (!entry.is_dir) {
        items.push(
            confined({ type: "action", label: t("filesMenus.openInEditor"), icon: MENU_ICON.openInEditor, onSelect: () => void openInEditor(model, path).catch(fail) }),
            openedHere({ type: "action", label: t("filesPreview.openDefault"), icon: MENU_ICON.open, onSelect: () => openWithDefaultApp(entry) })
        );
    } else {
        items.push({ type: "action", label: t("filesMenus.openTerminal"), icon: MENU_ICON.openTerminal, onSelect: () => void openTerminalHere(path, model.blockId, model.connection() || undefined).catch(fail) });
    }
    items.push(
        openedHere({ type: "action", label: revealInFileManagerLabel(entry.is_dir ? "folder" : "file"), icon: MENU_ICON.reveal, onSelect: () => void revealInOs(path, model.blockId).catch(fail) }),
        { type: "separator" },
        { type: "action", label: t("browserMenu.cut"), icon: MENU_ICON.cut, shortcut: shortcutFor("files:cut"), onSelect: () => model.copyToClipboard("cut", many ? list : [entry]) },
        { type: "action", label: t("blockFrame.copy"), icon: MENU_ICON.copy, shortcut: shortcutFor("files:copy"), onSelect: () => model.copyToClipboard("copy", many ? list : [entry]) },
        { type: "action", label: many && count > 1 ? t("filesMenus.copyPaths", { count }) : t("infoCard.copyPath"), icon: MENU_ICON.copy, onSelect: () => copyPaths(many ? list : [entry]) },
        { type: "separator" },
        { type: "action", label: t("tabMenu.rename"), icon: MENU_ICON.rename, shortcut: shortcutFor("files:rename"), disabled: many, onSelect: () => model.setRenaming(entry.name) },
        thisComputer({ type: "action", label: many && count > 1 ? t("filesMenus.trashMany", { count }) : t("filesMenus.trash"), icon: MENU_ICON.delete, shortcut: shortcutFor("files:trash"), onSelect: () => void model.trash(many ? list : [entry]) }),
        {
            type: "action",
            label: t("filesMenus.deletePermanently"), icon: MENU_ICON.deletePermanently,
            shortcut: shortcutFor("files:deletePermanently"),
            danger: true,
            onSelect: () => askDeletePermanently(many ? list : [entry]),
        }
    );
    return forHost(model, items);
};


export const buildFolderMenu = (model: FilesModel, actions: Pick<RowMenuActions, "openInNewTab">): ContextMenuItem[] => {
    const { openInNewTab } = actions;
    const fail = (err: unknown) => model.setStatus({ text: errorText(err), tone: "error" });
    return forHost(model, [
        { type: "action", label: t("filesToolbar.newFolder"), icon: MENU_ICON.newFolder, shortcut: shortcutFor("files:newFolder"), onSelect: () => void model.createNew("dir") },
        { type: "action", label: t("nativeMemory.create.newFile"), icon: MENU_ICON.newFile, onSelect: () => void model.createNew("file") },
        { type: "action", label: t("filesMenus.newTabHere"), icon: MENU_ICON.add, shortcut: shortcutFor("files:newTabHere"), onSelect: () => openInNewTab(model.path()) },
        pinItem(model, model.path()),
        {
            type: "action",
            label: clipboard()?.kind === "cut" ? t("filesMenus.pasteMove", { count: String(clipboard()!.paths.length) }) : clipboard() ? t("filesMenus.pasteCopy", { count: String(clipboard()!.paths.length) }) : t("browserMenu.paste"),
            icon: MENU_ICON.paste, shortcut: shortcutFor("files:paste"),
            disabled: !clipboard(),
            onSelect: () => void model.paste(),
        },
        { type: "separator" },
        { type: "action", label: t("filesMenus.openTerminal"), icon: MENU_ICON.openTerminal, onSelect: () => void openTerminalHere(model.path(), model.blockId, model.connection() || undefined).catch(fail) },
        openedHere({ type: "action", label: revealInFileManagerLabel("folder"), icon: MENU_ICON.reveal, onSelect: () => void revealInOs(model.path(), model.blockId).catch(fail) }),
        confined({ type: "action", label: t("filesMenus.copyFolderPath"), icon: MENU_ICON.copy, onSelect: () => void navigator.clipboard?.writeText(model.path()) }),
        { type: "separator" },
        confined({ type: "action", label: model.showHidden() ? t("editorTree.hideHidden") : t("editorTree.showHidden"), icon: model.showHidden() ? MENU_ICON.hide : MENU_ICON.show, onSelect: () => model.toggleHidden() }),
        { type: "action", label: model.treeEnabled() ? t("filesToolbar.asList") : t("filesMenus.asTree"), icon: model.treeEnabled() ? "list" : "folder-tree", onSelect: () => model.toggleTree() },
        { type: "action", label: model.columnsOn() ? t("filesToolbar.asList") : t("filesMenus.asColumns"), icon: model.columnsOn() ? "list" : "table-columns", onSelect: () => model.toggleColumns() },
        confined({ type: "action", label: t("toolchain.refresh"), icon: MENU_ICON.refresh, shortcut: shortcutFor("files:refresh"), onSelect: () => model.refresh() }),
        { type: "action", label: t("filesFooter.undo"), icon: MENU_ICON.undo, shortcut: shortcutFor("files:undo"), onSelect: () => void model.undo() },
    ]);
};

/**
 * The width tiers of the toolbar: `useWidthFit` sets one as the row's `data-fit` when the row is too
 * narrow for its buttons. files.scss hides a group of buttons at each, and the More menu offers them.
 */
export const TOOLBAR_TIERS = ["less", "least", "bare"] as const;

/** What the More menu needs of the view: how the list is drawn, and the toggle for it. */
type ToolbarMenuView = { grid: boolean; toggleViewMode: () => void };

/** The toolbar's More menu: the buttons its width tier has hidden, a group to each tier. */
export const buildToolbarMenu = (model: FilesModel, tier: string | undefined, view: ToolbarMenuView): ContextMenuItem[] => {
    const hidden = TOOLBAR_TIERS.indexOf(tier as (typeof TOOLBAR_TIERS)[number]) + 1;
    const items: ContextMenuItem[] = [];
    if (hidden >= 3) {
        items.push(
            { type: "action", label: t("browserNav.back"), icon: MENU_ICON.back, shortcut: shortcutFor("files:back"), disabled: !model.canBack(), onSelect: () => model.goBack() },
            { type: "action", label: t("browserNav.forward"), icon: MENU_ICON.forward, shortcut: shortcutFor("files:forward"), disabled: !model.canForward(), onSelect: () => model.goForward() },
            { type: "separator" }
        );
    }
    if (hidden >= 2) {
        items.push(
            { type: "action", label: t("filesToolbar.newFolder"), icon: MENU_ICON.newFolder, shortcut: shortcutFor("files:newFolder"), onSelect: () => void model.createNew("dir") },
            { type: "action", label: t("toolchain.refresh"), icon: MENU_ICON.refresh, shortcut: shortcutFor("files:refresh"), onSelect: () => model.refresh() },
            { type: "separator" }
        );
    }
    if (hidden >= 1) {
        items.push(
            { type: "action", label: model.showHidden() ? t("editorTree.hideHidden") : t("editorTree.showHidden"), icon: model.showHidden() ? MENU_ICON.hide : MENU_ICON.show, onSelect: () => model.toggleHidden() },
            { type: "action", label: view.grid ? t("filesToolbar.asList") : t("filesToolbar.asThumbs"), icon: view.grid ? "list" : "table-cells-large", onSelect: view.toggleViewMode }
        );
    }
    return items;
};
