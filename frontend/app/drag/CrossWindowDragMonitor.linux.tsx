// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * CrossWindowDragMonitor — Linux
 *
 * On Linux, WebKitGTK reliably delivers `dragend` to the source element even when
 * the drop occurs over a native app. No OLE fallback needed.
 */

import { atoms, getApi } from "@/store/global";
import { sleep } from "@/util/util";
import { WorkspaceService } from "@/app/store/services";
import { Logger } from "@/util/logger";
import { endedByEscape } from "./native-cancel";
import { dragWasStalled } from "./drag-stall";
import { maybeDroppedInAnotherWindow } from "./foreign-drop";
import { openTearOffWindow } from "./tear-off-pool-helper";
import { getTabGrabOffset } from "@/app/tab/tab-grab-offset";
import { onCleanup, onMount } from "solid-js";
import type { JSX } from "solid-js";
import { isSelfRelease } from "./pane-self-release";
import { paneTearOffOf } from "./pane-tearoff";
import { tearOffPane } from "./tear-off-pane";
import { getCurrentDragPayload, setCurrentDragPayload, type DragItemPayload } from "./drag-payload";
import { handlePaneTabDragEnd } from "./pane-tab-tearoff";
import { endReleasedSession } from "./drag-session";
import { onWindowDrag } from "./window-drag-events";

// The payload of the drag in progress has one holder for every platform (drag-payload.ts).
export { getCurrentDragPayload, setCurrentDragPayload };

function CrossWindowDragMonitor(): JSX.Element {
    let windowLabelRef: string | null = null;

    onMount(async () => {
        windowLabelRef = await getApi().getWindowLabel();
        Logger.debug("dnd:cross", "CrossWindowDragMonitor mounted (linux)", { windowLabel: windowLabelRef });

        const handleDragEnd = async (e: DragEvent) => {
            const dragSession = endReleasedSession("dragend");
            const payload = getCurrentDragPayload();
            setCurrentDragPayload(null);

            Logger.info("dnd:cross", "dragend fired", { hasPayload: !!payload, dropEffect: e.dataTransfer?.dropEffect });

            if (!payload) return;

            // Escape was pressed during this drag — abort here too, same
            // reasoning as the darwin variant (#2310).
            // The page doesn't see Escape during the OS drag, so also ask the
            // drag's end (native-cancel.ts); the effect is read before the await.
            const dropEffect = e.dataTransfer?.dropEffect;
            if (dragSession?.escaped || (await endedByEscape(dropEffect))) {
                Logger.info("dnd:cross", "cross-window drag aborted via Escape");
                return;
            }
            // The page was frozen for seconds during the drag (drag-stall.ts): it drew no guides, so where the
            // person let go is not a choice, and nothing is torn off.
            if (dragWasStalled()) {
                Logger.info("dnd:cross", "cross-window drag cancelled: the page was frozen during it");
                return;
            }

            // Drop coordinates straight from the DOM event. `screenX/Y` are
            // top-left-origin screen coords in CSS px (= DIP), which is what
            // CEF Views window positioning expects on Linux. Don't round-trip
            // through `get_cursor_point` — that command is Windows-only
            // (returns 0,0 on non-Windows builds, drag.rs's
            // `get_cursor_point`), which
            // would open the floater at the screen corner.
            const dropX = e.screenX;
            const dropY = e.screenY;

            await sleep(50);
            await handleCrossWindowDragEnd(payload, windowLabelRef, dropX, dropY, maybeDroppedInAnotherWindow(dropEffect));
        };

        // Suppress the "operation not allowed" cursor during a cross-window
        // drag. WebKitGTK (and all HTML5 DnD implementations) shows the
        // prohibited-circle cursor whenever the cursor is over a region with
        // no `dragover` preventDefault — i.e., everywhere outside our own
        // tab bar and the workspace surface. The JS-driven tear-off on
        // `dragend` then completes successfully, so the user sees a clear
        // mismatch: cursor says "no", behavior says "yes". Telling the
        // browser "this is a valid drop target everywhere" while a cross-
        // window drag is in flight (i.e. the drag payload is set) keeps
        // the cursor on the "move" affordance throughout, matching the
        // actual outcome. Gated on payload so we don't hijack unrelated DnD
        // sessions (file drops, etc.).
        const handleDragOver = (e: DragEvent) => {
            if (getCurrentDragPayload() == null) return;
            e.preventDefault();
            if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
        };

        const stopDragOver = onWindowDrag({ kinds: ["tile", "window-tab", "pane-tab"], over: handleDragOver });
        document.addEventListener("dragend", handleDragEnd);
        onCleanup(() => {
            stopDragOver();
            document.removeEventListener("dragend", handleDragEnd);
        });
    });

    return null;
}

async function handleCrossWindowDragEnd(
    payload: DragItemPayload,
    sourceWindow: string | null,
    dropX: number,
    dropY: number,
    maybeElsewhere = false,
) {
    // `get_cursor_point` is a Windows-only host command (GetCursorPos); on
    // Linux it returns 0,0. Use the DOM drop coordinates (top-left origin,
    // CSS px = DIP) — correct for CEF Views positioning.
    const cursorPoint = { x: dropX, y: dropY };

    let windows: string[];
    try {
        windows = await getApi().listWindows();
    } catch (e) {
        Logger.error("dnd:cross", "failed to list windows", { error: String(e) });
        return;
    }

    const api = getApi();
    const src = sourceWindow ?? "main";
    const workspace = atoms.workspace() as Workspace | undefined;
    const activeTabId = atoms.activeTabId();

    if (!workspace) {
        Logger.warn("dnd:cross", "no workspace found — aborting cross-window drag");
        return;
    }

    let dragPayloadForApi: { blockId?: string; tabId?: string };
    let dragType: "pane" | "tab";
    let tearOffMembers: string[] = [];

    // A single Pane Tab: its own rules (in-window guard, stack-safe source
    // removal, rollback). SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §3.5.
    if (payload.kind === "pane-tab") {
        await handlePaneTabDragEnd(payload, sourceWindow, cursorPoint, "linux");
        return;
    }

    if (payload.kind === "tile") {
        // The whole pane goes: every tab of its stack, not only the visible
        // one (the host's drag session still only needs the visible block).
        const tearOff = paneTearOffOf(payload.node);
        if (!tearOff) return;
        dragPayloadForApi = { blockId: tearOff.blockId };
        tearOffMembers = tearOff.members;
        dragType = "pane";
    } else {
        dragPayloadForApi = { tabId: payload.tabId };
        dragType = "tab";
    }

    // Hoisted so the catch can release the session even when startCrossDrag
    // succeeded but a later step (TearOffBlock / drop) threw.
    let dragId: string | null = null;
    try {
        dragId = await api.startCrossDrag(dragType, src, workspace.oid, activeTabId, dragPayloadForApi);
        let targetWindow = await api.updateCrossDrag(dragId, cursorPoint.x, cursorPoint.y);
        // Released over its own pane: it tears off here, whatever window the host says is under it.
        if (isSelfRelease(payload)) targetWindow = null;
        // The window it was dropped on claims the drop from its own `drop`
        // (foreign-drop.ts), which can land just after this dragend.
        else if (!targetWindow && maybeElsewhere) {
            await sleep(150);
            targetWindow = await api.updateCrossDrag(dragId, cursorPoint.x, cursorPoint.y);
        }

        if (targetWindow && targetWindow !== src) {
            await performCrossWindowDrop(dragType, dragPayloadForApi, workspace.oid, activeTabId);
            await api.completeCrossDrag(dragId, targetWindow, cursorPoint.x, cursorPoint.y);
        } else if (!targetWindow) {
            await performTearOff(dragType, dragPayloadForApi, tearOffMembers, workspace.oid, activeTabId, cursorPoint.x, cursorPoint.y, sourceWindow);
            await api.completeCrossDrag(dragId, null, cursorPoint.x, cursorPoint.y);
        } else {
            await api.cancelCrossDrag(dragId);
        }
    } catch (e) {
        Logger.error("dnd:cross", "cross-window drag error", { error: String(e), dragType, dragPayloadForApi });
        // CRITICAL: release the host drag session so a failed drop/tear-off
        // can't jam every future tear-off with "drag session already active".
        if (dragId) { try { await api.cancelCrossDrag(dragId); } catch {} }
    }
}

async function performCrossWindowDrop(
    _dragType: "pane" | "tab",
    _payload: { blockId?: string; tabId?: string },
    _sourceWsId: string,
    _sourceTabId: string
) {}

async function performTearOff(
    dragType: "pane" | "tab",
    payload: { blockId?: string; tabId?: string },
    members: string[],
    sourceWsId: string,
    sourceTabId: string,
    screenX: number,
    screenY: number,
    sourceWindowLabel: string | null = null,
) {
    const api = getApi();
    if (dragType === "pane" && payload.blockId) {
        // PANE → chromeless floating window (just the pane: no tab bar, no widget bar): tear-off-pane.ts.
        // See docs/specs/SPEC_LINUX_FLOATING_PANE_TEAROFF_2026_05_30.md.
        await tearOffPane({ pane: { blockId: payload.blockId, members }, sourceTabId, sourceWsId, screenX, screenY, sourceWindowLabel });
    } else if (dragType === "tab" && payload.tabId) {
        const newWsId = await WorkspaceService.TearOffTab(payload.tabId, sourceWsId);
        if (newWsId) {
            // Tab anchor in DIP — screenX/Y are DOM `e.screenX/Y` (CSS px =
            // DIP), and `getTabGrabOffset()` is also DOM client-space (DIP).
            // Linux CEF Views positions in DIP, so no DPR scale (the win32
            // sibling needs `* dpr` because `get_cursor_point` there returns
            // physical px from `GetCursorPos`).
            const grabOffset = getTabGrabOffset();
            const tabAnchorX = grabOffset ? screenX - grabOffset.x : undefined;
            const tabAnchorY = grabOffset ? screenY - grabOffset.y : undefined;
            await openTearOffWindow(
                api,
                newWsId,
                screenX,
                screenY,
                window.outerWidth,
                window.outerHeight,
                tabAnchorX,
                tabAnchorY,
            );
        }
    }
}

export { CrossWindowDragMonitor };
