// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The pane menu's "Pin to window" / "Unpin from window" (docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md §8).

import { isPinned } from "@/app/workspace/pin-band";
import { atoms } from "@/app/store/global";
import { togglePin } from "@/app/store/pin-actions";
import { MENU_ICON } from "@/app/util/menu-icons";
import { shortcutFor } from "@/app/keybindings";

/** A floating pane is its own window: it has "Always on top" instead, and is not pinnable. */
function isFloatingWindow(): boolean {
    return (new URLSearchParams(window.location.search).get("windowLabel") ?? "").startsWith("floating-");
}

/** The pane menu's pin entry for `blockId`; nothing on a floating pane. */
export function pinMenuItems(blockId: string): ContextMenuItem[] {
    if (isFloatingWindow()) return [];
    const pinned = isPinned(atoms.workspace(), blockId);
    return [
        {
            label: pinned ? "Unpin from window" : "Pin to window",
            icon: pinned ? MENU_ICON.unpin : MENU_ICON.pin,
            sublabel: shortcutFor("pane:togglePin") || undefined,
            click: () => void togglePin(blockId),
        },
    ];
}
