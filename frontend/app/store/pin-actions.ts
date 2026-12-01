// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Pinning a pane to its window, and unpinning it (docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md §5.4). The server
// does the work (`PinBlockToWindow`, `UnpinBlockFromWindow`); this picks the edge and the thickness for a pin from
// where the pane is on screen, and says why a pin was refused.

import { isPinned, nearestEdge, pinBandOf, sizeFor, type Rect } from "@/app/workspace/pin-band";
import { atoms, MOS, pushNotification } from "./global";
import * as services from "./services";

const TAB_AREA_SELECTOR = "[data-pin-area]";

function rectOf(el: Element | null): Rect | null {
    if (!el) return null;
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0 ? { left: r.left, top: r.top, width: r.width, height: r.height } : null;
}

/** Where a pane being pinned goes: the edge it is nearest to and its own thickness, read from the screen. A pane that is
 *  not on screen pins to the left at the default thickness. */
export function pinPlacementFor(blockId: string): { edge: PinEdge; size: number } {
    const area = rectOf(document.querySelector(TAB_AREA_SELECTOR));
    const paneEl = [...document.querySelectorAll(`${TAB_AREA_SELECTOR} [data-blockid]`)].find((el) => el.getAttribute("data-blockid") === blockId);
    const pane = rectOf(paneEl ?? null);
    if (!area || !pane) return { edge: "left", size: 0.3 };
    const edge = nearestEdge(pane, area);
    return { edge, size: sizeFor(edge, pane, area) };
}

/** Whether the pane `blockId` is pinned: it has a pin, or it is another tab of a pinned pane's stack (the pin shelf holds
 *  every tab of a pinned pane). Reactive: the shelf tab is read through its atom, so a memo that calls this re-runs when the
 *  shelf's block list changes, whichever of the workspace and the tab updates first. */
export function paneIsPinned(blockId: string): boolean {
    const ws = atoms.workspace();
    const shelf = ws?.pinshelftabid ? (MOS.getMuxObjectAtom<Tab>(MOS.makeORef("tab", ws.pinshelftabid))()?.blockids ?? []) : [];
    return isPinned(ws, blockId, shelf);
}

function say(title: string, message: string): void {
    pushNotification({
        icon: "fa-thumbtack",
        title,
        message,
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + 6000,
    });
}

/** Pin the pane `blockId` of the tab that is showing. */
export async function pinPane(blockId: string): Promise<void> {
    const ws = atoms.workspace();
    const tabId = atoms.activeTabId();
    if (!ws || !tabId || paneIsPinned(blockId)) return;
    const { edge, size } = pinPlacementFor(blockId);
    try {
        await services.WorkspaceService.PinBlockToWindow(ws.oid, blockId, tabId, edge, size);
    } catch (e) {
        say("Not pinned", String(e instanceof Error ? e.message : e));
    }
}

/** Unpin `blockId`: it becomes a pane of the tab that is showing. */
export async function unpinPane(blockId: string): Promise<void> {
    const ws = atoms.workspace();
    const tabId = atoms.activeTabId();
    if (!ws || !paneIsPinned(blockId)) return;
    try {
        await services.WorkspaceService.UnpinBlockFromWindow(ws.oid, blockId, tabId ?? "");
    } catch (e) {
        say("Not unpinned", String(e instanceof Error ? e.message : e));
    }
}

/** Pin the pane if it is not pinned, unpin it if it is. */
export function togglePin(blockId: string): Promise<void> {
    return paneIsPinned(blockId) ? unpinPane(blockId) : pinPane(blockId);
}

/** Change the band's edge or thickness: every pinned pane follows it. */
export async function setPinBand(edge: PinEdge, size: number): Promise<void> {
    const ws = atoms.workspace();
    const band = pinBandOf(ws);
    if (!ws || !band) return;
    try {
        await services.WorkspaceService.SetPin(ws.oid, band.blockIds[0], edge, size);
    } catch (e) {
        say("Pin band not changed", String(e instanceof Error ? e.message : e));
    }
}
