// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { atoms, getApi } from "@/store/global";
import { hostHas } from "@/util/host-caps";
import { OPACITY_MENUS_NOTE, pageCarriesWindowFade } from "@/util/window-fade";
import { fireAndForget } from "@/util/util";
import {
    currentWindowLabel,
    currentWindowOpacity,
    currentWindowTheme,
    setCurrentWindowTheme,
} from "@/app/store/window-appearance";
import { liveWindowOpacity, setWindowOpacityFor } from "@/app/store/window-opacity-store";
import { windowId } from "@/app/store/window-identity";
import { devModeOn } from "@/app/store/dev-mode";
import { OMARCHY_THEME_OPTIONS, THEME_OPTIONS } from "@/app/menu/base-menus";
import { commandMenuParts } from "@/app/store/command-menu-parts";
import { refreshWorkspaceList, workspaceList, workspaceName } from "@/app/store/user-workspace";
import { createEffect, createMemo, on, onCleanup } from "solid-js";

export interface LogoMenuProps {
    /**
     * Where the button sits in the header. "left" (default) opens the
     * flyout aligned to the left edge; "right" (macOS far-right) opens it
     * aligned to the right edge so it can't overflow off the window frame.
     */
    position?: "left" | "right";
}

// Every mounted logo menu's close, so the "…" More dropdown can close it when
// it opens beside it (action-widgets.tsx): on macOS both sit at the right of
// the header, and a More opened by hover drew over an open logo menu.
const logoMenuClosers = new Set<() => void>();

/** Closes the logo menu if it is open. */
export function closeLogoMenu(): void {
    for (const close of logoMenuClosers) close();
}

/** Run one of ☰ → Workspaces' actions (workspaces.ts, loaded when used). */
function workspaceAction(run: (m: typeof import("./workspaces")) => Promise<void> | void): () => void {
    return () => fireAndForget(async () => run(await import("./workspaces")));
}

// Theme and Opacity both act on this window only (SPEC_PER_WINDOW_THEME_AND_OPACITY_
// 2026_10_12). Settings → Appearance holds the default for windows
// that have no value of their own.
function buildThemeItems(): MenuItem[] {
    // AgentMux's themes, then the Omarchy skin's palettes under a submenu of their own.
    const item = (opt: { id: string; label: string }): MenuItem => ({
        label: opt.label,
        get checked() {
            return currentWindowTheme() === opt.id;
        },
        keepOpen: true,
        onClick: () => fireAndForget(() => setCurrentWindowTheme(opt.id)),
    });
    return [
        ...THEME_OPTIONS.map(item),
        {
            label: "Omarchy",
            keepOpen: true,
            get checked() {
                return OMARCHY_THEME_OPTIONS.some((o) => o.id === currentWindowTheme());
            },
            subItems: OMARCHY_THEME_OPTIONS.map(item),
        },
    ];
}

function buildOpacityItems(): MenuItem[] {
    // The status bar panel's slider sets the same value, so the check
    // follows a drag in progress too. A value between steps checks the
    // nearest one.
    const opacityStep = (): number => {
        const label = currentWindowLabel();
        const live = label ? liveWindowOpacity(label) : undefined;
        return Math.round((live ?? currentWindowOpacity()) * 20) / 20;
    };
    const items: MenuItem[] = [];
    for (let pct = 100; pct >= 35; pct -= 5) {
        const value = pct / 100;
        items.push({
            label: `${pct}%`,
            get checked() {
                return Math.abs(value - opacityStep()) < 0.001;
            },
            keepOpen: true,
            onClick: () => {
                const label = currentWindowLabel();
                if (!label) return;
                setWindowOpacityFor({ label, windowId: windowId() || null }, value, "commit");
            },
        });
    }

    // This session fades the whole window with the operating system (the app started opaque, which keeps sharp text
    // at 100%), so menus fade with it; the next start carries the opacity in the page. Said where the choice is made.
    if (!pageCarriesWindowFade()) {
        items.push({ label: "", divider: true, keepOpen: true }, { label: OPACITY_MENUS_NOTE, keepOpen: true });
    }

    return items;
}

function buildWorkspacesItem(openWorkspaceItems: () => MenuItem[]): MenuItem {
    return {
        // SPEC_WORKSPACES_2026_10_23.md §3.2. Import… and Export…
        // replace Save layout… and Open layout….
        label: "Workspaces",
        icon: "grip",
        subItems: [
            {
                label: "New Workspace…",
                icon: "plus",
                onClick: workspaceAction((m) => m.newWorkspace()),
            },
            {
                label: "Open Workspace",
                icon: "folder-open",
                subItems: openWorkspaceItems(),
            },
            {
                label: "Import…",
                icon: "file-import",
                onClick: workspaceAction((m) => m.importWorkspace()),
            },
            {
                label: "Export…",
                icon: "file-export",
                onClick: workspaceAction((m) => m.exportWorkspace()),
            },
            { label: "", divider: true },
            {
                label: "Rename workspace…",
                icon: "pen",
                onClick: workspaceAction((m) => m.renameWorkspacePrompt()),
            },
            {
                label: "Delete workspace…",
                icon: "trash-can",
                onClick: workspaceAction((m) => m.deleteWorkspacePrompt()),
            },
        ],
    };
}

function buildMenuItems(openWorkspaceItems: () => MenuItem[]): MenuItem[] {
    const themeSubItems = buildThemeItems();
    const opacitySubItems = buildOpacityItems();
    const newTab = commandMenuParts("tab:new");
    const newWindow = commandMenuParts("window:new");
    const palette = commandMenuParts("view:command-palette");
    const reload = commandMenuParts("window:reload");

    return [
        // Name, key and action come from the command registry by id (command-menu-parts.ts), so a
        // rename or a rebinding reaches the menu: "Cmd" is Alt on Windows/Linux.
        { label: newTab.label, icon: "plus", shortcut: newTab.shortcut, onClick: newTab.run },
        { label: "", divider: true },
        ...(hostHas("multiWindow")
            ? [
                  { label: newWindow.label, icon: "window-restore", shortcut: newWindow.shortcut, onClick: newWindow.run },
                  { label: "", divider: true },
              ]
            : []),
        {
            label: "Theme",
            icon: "palette",
            subItems: themeSubItems,
        },
        ...(hostHas("windowTransparency")
            ? [
                  {
                      label: "Opacity",
                      icon: "circle-half-stroke",
                      subItems: opacitySubItems,
                  },
              ]
            : []),
        buildWorkspacesItem(openWorkspaceItems),
        { label: "", divider: true },
        // Settings, Connectors, Memory and Toolchain open from the widget
        // bar, the palette and (Settings) its shortcut, not from here
        // (SPEC_WORKSPACES_2026_10_23.md §3).
        { label: palette.label, icon: "magnifying-glass", shortcut: palette.shortcut, onClick: palette.run },
        // Only in dev mode. Reading it here makes this memo rebuild once
        // when the setting changes, which never happens with the menu open.
        ...(devModeOn()
            ? [
                  {
                      label: "DevTools",
                      icon: "code",
                      onClick: () => getApi().toggleDevtools(),
                  },
              ]
            : []),
        {
            label: "Online Docs",
            icon: "book",
            onClick: () => getApi().openExternal("https://docs.agentmux.ai"),
        },
        // A way out when the window shows nothing or stops following its tabs
        // (the stuck-window offer in workspace.tsx is not always there).
        { label: reload.label, icon: "rotate-right", onClick: reload.run },
        { label: "", divider: true },
        {
            label: "Exit",
            icon: "right-from-bracket",
            // Warns first when an agent in this window is working.
            onClick: () =>
                fireAndForget(async () => {
                    const { requestCloseWindow } = await import("./window-close");
                    await requestCloseWindow();
                }),
        },
    ];
}

/** The logo menu's items for a window, the workspaces it lists, and the close the More menu calls. */
export function createLogoMenu(props: LogoMenuProps) {
    let close: (() => void) | undefined;
    onCleanup(() => {
        if (close) logoMenuClosers.delete(close);
    });
    // Open Workspace lists the workspaces: asked for again whenever the open
    // one, or its name, changes.
    createEffect(
        on(
            () => [atoms.client()?.meta?.["workspace:current"], workspaceName(atoms.client())],
            () => void refreshWorkspaceList()
        )
    );
    // Every workspace, the most recently opened first, the open one checked.
    // Before srv has answered, the open one alone.
    const openWorkspaceItems = (): MenuItem[] => {
        const list = workspaceList();
        const shown = list.length > 0 ? list : [{ id: "", name: workspaceName(atoms.client()), current: true }];
        return shown.map((w) => ({
            label: w.name,
            checked: w.current,
            onClick: workspaceAction((m) => m.switchWorkspace(w)),
        }));
    };

    // Theme and Opacity stay open while the user tries values (keepOpen),
    // so a choice must not rebuild the items: that would remount the open
    // submenu under the cursor. The memo reads no reactive state but the
    // list of workspaces; each item's `checked` getter does, and
    // FlyoutMenu reads it in JSX.
    const menuItems = createMemo((): MenuItem[] => buildMenuItems(openWorkspaceItems));

    const atRight = (): boolean => props.position === "right";

    const registerClose = (fn: () => void): void => {
        close = fn;
        logoMenuClosers.add(fn);
    };

    return { menuItems, atRight, registerClose };
}
