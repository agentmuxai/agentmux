// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The pane menu's "Pin to window tab" / "Unpin from window tab" (docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md §9).
// A docked pane's pin is a menu action only: its header has no thumbtack (2026-12-11). A floating window's "Always on Top"
// is `floating-ontop.tsx`'s: a header tack and the menu's first row.

import { atoms } from "@/app/store/global";
import { paneIsPinned, togglePin } from "@/app/store/pin-actions";
import { pinnedPane } from "@/app/store/pin-state";
import { MENU_ICON } from "@/app/util/menu-icons";
import { shortcutFor } from "@/app/keybindings";
import type { PaneMenuSection } from "./pane-actions";
import { t } from "@/app/i18n/i18n";

/** A floating pane is its own window: it has "Always on top" instead, and is not pinnable. */
function isFloatingWindow(): boolean {
    return (new URLSearchParams(window.location.search).get("windowLabel") ?? "").startsWith("floating-");
}

/** The menu sections a pinned pane does not get. Magnify: it is drawn at its own place in every tab, so it is not
 *  maximized. Split, while a tab that is not its own is showing: the new pane would open in its own tab, off screen. */
export function pinnedMenuOmit(blockId: string): PaneMenuSection[] {
    const pane = pinnedPane();
    if (!pane?.members.includes(blockId)) return [];
    return pane.tabId !== atoms.activeTabId() ? ["magnify", "split"] : ["magnify"];
}

/** The pane menu's pin entry for `blockId`; nothing on a floating pane. */
export function pinMenuItems(blockId: string): ContextMenuItem[] {
    if (isFloatingWindow()) return [];
    const pinned = paneIsPinned(blockId);
    return [
        {
            label: pinned ? t("pinMenu.unpin") : t("pinMenu.pin"),
            icon: pinned ? MENU_ICON.unpin : MENU_ICON.pin,
            sublabel: shortcutFor("pane:togglePin") || undefined,
            click: () => void togglePin(blockId),
        },
    ];
}
