// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { atoms, getApi } from "@/store/global";
import { hostHas } from "@/util/host-caps";
import { OPACITY_MENUS_NOTE, pageCarriesWindowFade } from "@/util/window-fade";
import { fireAndForget } from "@/util/util"; // instant-path: allow the Workspaces actions use it, never the theme click
import {
    applyTheme,
    currentWindowLabel,
    currentWindowOpacity,
    currentWindowTheme,
} from "@/app/store/window-appearance";
import { liveWindowOpacity, setWindowOpacityFor } from "@/app/store/window-opacity-store";
import { nearestStep, OPACITY_STEPS } from "@/app/store/window-opacity/steps";
import { windowId } from "@/app/store/window-identity";
import { devModeOn } from "@/app/store/dev-mode";
import { THEME_OPTIONS } from "@/app/menu/base-menus";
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
    // instant-path: allow the Workspaces items load their module lazily, never the theme click
    return () => fireAndForget(async () => run(await import("./workspaces")));
}

// Theme and Opacity both act on this window only (SPEC_PER_WINDOW_THEME_AND_OPACITY_
// 2026_10_12). Settings → Appearance holds the default for windows
// that have no value of their own.
function buildThemeItems(): MenuItem[] {
    // The themes are the Omarchy palettes, in Omarchy's order; the first is the default.
    return THEME_OPTIONS.map((opt) => ({
        label: opt.label,
        get checked() {
            return currentWindowTheme() === opt.id;
        },
        keepOpen: true,
        // The click paints this window in the new theme in its own task; the JS theme and the write follow the frame
        // (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.2). No fire-and-forget: there is nothing to wait for here.
        onClick: () => applyTheme(opt.id),
    }));
}

function buildOpacityItems(): MenuItem[] {
    // The status bar panel's slider sets the same value, so the check
    // follows a drag in progress too. A value between steps checks the
    // nearest one.
    const opacityStep = (): number => {
        const label = currentWindowLabel();
        const live = label ? liveWindowOpacity(label) : undefined;
        return nearestStep(live ?? currentWindowOpacity());
    };
    const items: MenuItem[] = [];
    for (const value of [...OPACITY_STEPS].reverse()) {
        items.push({
            label: `${Math.round(value * 100)}%`,
            get checked() {
                return value === opacityStep();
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
        // SPEC_WORKSPACES_2026_10_23.md §3.2. Export and Import are in Settings → Window → Workspaces.
        label: t("settings.window.group.workspaces"),
        icon: "grip",
        subItems: [
            {
                label: t("logoMenu.newWorkspace"),
                icon: "plus",
                onClick: workspaceAction((m) => m.newWorkspace()),
            },
            {
                label: t("logoMenu.openWorkspace"),
                icon: "folder-open",
                subItems: openWorkspaceItems(),
            },
            { label: "", divider: true },
            {
                label: t("logoMenu.renameWorkspace"),
                icon: "pen",
                onClick: workspaceAction((m) => m.renameWorkspacePrompt()),
            },
            {
                label: t("logoMenu.deleteWorkspace"),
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
            label: t("settings.appearance.theme.label"),
            icon: "palette",
            subItems: themeSubItems,
        },
        ...(hostHas("windowTransparency")
            ? [
                  {
                      label: t("settings.appearance.opacity.label"),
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
                      label: t("hostPopover.devtools"),
                      icon: "code",
                      onClick: () => getApi().toggleDevtools(),
                  },
              ]
            : []),
        {
            label: t("logoMenu.docs"),
            icon: "book",
            onClick: () => getApi().openExternal("https://docs.agentmux.ai"),
        },
        { label: "", divider: true },
        {
            // It closes this window. Where AgentMux stays up after its last window closes (the tray's Quit ends it),
            // it doesn't say "Exit". The host knows; the "Keep running" setting doesn't (no tray, or not restarted).
            get label() {
                return getApi().getAboutModalDetails()?.keepsRunning ? t("logoMenu.closeWindow") : t("logoMenu.exit");
            },
            icon: "right-from-bracket",
            // Warns first when an agent in this window is working.
            onClick: () =>
                fireAndForget(async () => { // instant-path: allow the Exit action closes the window; the theme click is above
                    const { requestCloseWindow } = await import("./window-close"); // instant-path: allow the Exit action closes the window; the theme click is above
                    await requestCloseWindow(); // instant-path: allow the Exit action closes the window; the theme click is above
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
