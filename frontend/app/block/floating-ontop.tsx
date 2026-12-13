// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Always on top" for floating panes — the header tack, and a row of the pane's right-click menu.
// docs/specs/SPEC_FLOATING_PANE_ALWAYS_ON_TOP_2026_09_27.md
//
// While tacked, a floating pane stays above every window of this AgentMux
// instance (not above other apps). The host applies the z-order and records
// `pane:floating_ontop` on the block; the tack and the menu read that meta, so
// the block is the single source of truth, and a reloaded floater re-applies it.
//
// A docked pane has no tack in its header (its pin is a menu row only, 2026-12-11), but a floating pane keeps one:
// pinning a floater is the control the person reaches for, and the control bar is where they look (2026-12-12).

import { hostHas } from "@/util/host-caps";
import { getApi } from "@/util/app-api";
import { atoms } from "@/app/store/global";
import * as MOS from "@/app/store/mos";
import { DeclIconButton } from "@/app/element/ui/DeclIconButton";
import type { SignalAtom } from "@/util/util";
import type { JSX } from "solid-js";
import { isWindows } from "@/util/platformutil";
import { MENU_ICON } from "@/app/util/menu-icons";
import { floaterPaneBlockId } from "@/app/workspace/floater-panes";
import { createEffect, createMemo } from "solid-js";

import { isFloatingOnTop } from "./floating-ontop-meta";

export { isFloatingOnTop } from "./floating-ontop-meta";
import { t } from "@/app/i18n/i18n";

/** The floating window this page is, from its `?windowLabel=floating-…` URL param; null everywhere else. */
function floatingWindowLabel(): string | null {
    const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "";
    return label.startsWith("floating-") ? label : null;
}

/** Show the tack? Floaters only, on a host that supports it. Phase 1 is
 *  Windows-only (spec §7) — the host command errors elsewhere. */
export function canTackFloatingPane(floatingLabel: string | null): boolean {
    return floatingLabel != null && hostHas("floatingAlwaysOnTop") && isWindows();
}

/** Tack / untack a floating pane. Errors are logged, not thrown: a click that
 *  fails leaves the meta — and so the menu's check — unchanged. */
function setFloatingOnTop(label: string, blockId: string, on: boolean): void {
    getApi().windows.setFloatingAlwaysOnTop(label, blockId, on).catch(console.error);
}

/** Re-apply a stored tack when a floating window (re)loads (spec §6.2): the
 *  window is a fresh HWND after a page reload or a pool promote, so the host
 *  has to be told again. Runs once per block, as soon as the block has
 *  loaded. Call inside the floating window's component. */
export function useReapplyFloatingOnTop(label: () => string, blockId: () => string | undefined): void {
    let checkedBlock: string | null = null;
    createEffect(() => {
        const id = blockId();
        const lbl = label();
        if (!id || id === checkedBlock) return;
        const block = MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", id))();
        if (!block) return; // not loaded yet — the effect re-runs when it is
        checkedBlock = id;
        if (isFloatingOnTop(block.meta) && canTackFloatingPane(lbl.startsWith("floating-") ? lbl : null)) {
            setFloatingOnTop(lbl, id, true);
        }
    });
}

/** Header tack for a floating pane: a `toggleiconbutton`, highlighted in the theme accent color while on (a pressed
 *  chrome button, ui.scss), placed with the window controls before Redock and Maximize. */
export function FloatingAlwaysOnTopButton(props: { label: string; blockId: string }): JSX.Element {
    const onTop = createMemo(() => isFloatingOnTop(MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", props.blockId))()?.meta));
    // A fake SignalAtom: the read tracks the block meta; the write asks the host, whose meta write-through flips the read.
    const active = (() => onTop()) as SignalAtom<boolean>;
    active._set = (next: boolean | ((prev: boolean) => boolean)) => {
        const on = typeof next === "function" ? next(onTop()) : next;
        setFloatingOnTop(props.label, props.blockId, on);
    };
    const decl: ToggleIconButtonDecl = {
        elemtype: "toggleiconbutton",
        icon: "thumbtack",
        title: t("floatingOnTop.alwaysOnTop"),
        active,
    };
    return <DeclIconButton decl={decl} className="block-frame-ontop" />;
}

/** The menu's "Always on Top" row for a floating window: a check while the window is tacked. Nothing on a docked pane,
 *  and nothing on a host without the tack (Windows only, spec §7). `blockId` is the pane the menu was opened on; the
 *  tack belongs to the window, so it is recorded on the floating tab's first block, as the header button did. */
export function floatingOnTopMenuItems(blockId: string): ContextMenuItem[] {
    const label = floatingWindowLabel();
    if (!canTackFloatingPane(label)) return [];
    const tabId = atoms.activeTabId();
    const target = (tabId ? floaterPaneBlockId(tabId) : undefined) ?? blockId;
    const on = isFloatingOnTop(MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", target))()?.meta);
    return [
        {
            label: t("floatingOnTop.alwaysOnTop"),
            icon: MENU_ICON.pin,
            type: "checkbox",
            checked: on,
            click: () => setFloatingOnTop(label!, target, !on),
        },
    ];
}
