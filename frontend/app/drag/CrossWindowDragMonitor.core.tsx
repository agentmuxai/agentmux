// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shared body of the macOS and Linux CrossWindowDragMonitor.
 *
 * On both, WebKit reliably delivers `dragend` to the source element even when
 * the drop occurs over a native app. No OLE fallback is needed. The platform
 * files pass the few differences (tear-off options, foreign-drop retry, pane-tab
 * platform name, tab tear-off anchor).
 */

import { atoms, getApi } from "@/store/global";
import { askBeforeMoving } from "@/app/view/editor/editor-unsaved-reveal";
import { sleep } from "@/util/util";
import { isSelfRelease } from "./pane-self-release";
import { paneDragPayload, paneTearOffOf } from "./pane-tearoff";
import { tearOffPane } from "./tear-off-pane";
import { tearOffTabToWindow } from "./tear-off-tab";
import { takenByAnotherWindow } from "./tab-handover";
import { mayTearOff } from "./tab-leaving";
import { getCurrentDragPayload, isTabHeldInWindow, setCurrentDragPayload, type DragItemPayload } from "./drag-payload";
import { handlePaneTabDragEnd, type Platform } from "./pane-tab-tearoff";
import { Logger } from "@/util/logger";
import { endedByEscape } from "./native-cancel";
import { dragWasStalled } from "./drag-stall";
import { onCleanup, onMount } from "solid-js";
import type { JSX } from "solid-js";
import { endReleasedSession } from "./drag-session";
import { onWindowDrag } from "./window-drag-events";

type Api = ReturnType<typeof getApi>;

export type CrossWindowDragPlatform = {
    label: Extract<Platform, "darwin" | "linux">;
    maybeElsewhere: (dropEffect: string | undefined) => boolean;
    /** A window tab tears off on dragend unless the platform's foreign-drop path claims it. */
    tabsClearHitWindow: boolean;
    retryWhenMaybeElsewhere: boolean;
    tearOffPaneOptions: (sourceWindowLabel: string | null) => { sourceWindowLabel?: string | null };
    openTabTearOffWindow: (api: Api, newWsId: string, screenX: number, screenY: number) => Promise<unknown>;
};

function CrossWindowDragMonitor(props: { platform: CrossWindowDragPlatform }): JSX.Element {
    const platform = props.platform;
    let windowLabelRef: string | null = null;

    onMount(async () => {
        windowLabelRef = await getApi().getWindowLabel();
        Logger.debug("dnd:cross", `CrossWindowDragMonitor mounted (${platform.label})`, { windowLabel: windowLabelRef });

        const handleDragEnd = async (e: DragEvent) => {
            const dragSession = endReleasedSession("dragend");
            const payload = getCurrentDragPayload();
            setCurrentDragPayload(null);

            Logger.info("dnd:cross", "dragend fired", { hasPayload: !!payload, dropEffect: e.dataTransfer?.dropEffect });

            if (!payload) return;

            // Escape was pressed during this drag (see the CGEventTap-driven
            // tabdrag:escape-pressed listener in tab-tearoff-events.ts, or the
            // DOM keydown fallback in tab-reorder.ts) — abort here too. This
            // handler is the genuine cross-window tear-off/merge commit path
            // (reached when the drop lands outside this window's own tab
            // strip's pragmatic-dnd monitor entirely, e.g. onto another
            // AgentMux window or the desktop); without this check, an escaped
            // drag could still spawn a tear-off window or merge via this path
            // even though tab-reorder.ts's onDrop no-ops for the in-window case.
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
            // top-left-origin screen coords in CSS px (= DIP), which is exactly
            // what CEF Views window positioning expects on macOS/Linux — no host
            // `get_cursor_point` round-trip needed (that command is a Windows-
            // only `GetCursorPos`; its non-Windows stub returns 0,0, which would
            // open the floater in the screen corner).
            const dropX = e.screenX;
            const dropY = e.screenY;

            await sleep(50);
            await handleCrossWindowDragEnd(payload, windowLabelRef, dropX, dropY, platform, platform.maybeElsewhere(dropEffect));
        };

        // Suppress the "operation not allowed" cursor during a cross-window
        // drag. WebKit (and all HTML5 DnD implementations) shows the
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
    platform: CrossWindowDragPlatform,
    maybeElsewhere = false,
) {
    // `get_cursor_point` is a Windows-only host command (GetCursorPos); on
    // macOS/Linux it returns 0,0. Use the DOM drop coordinates (top-left origin,
    // CSS px = DIP) instead — correct for CEF Views positioning and for the
    // cross-window hit-test below.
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
        await handlePaneTabDragEnd(payload, sourceWindow, cursorPoint, platform.label);
        return;
    }

    if (payload.kind === "tile") {
        // The whole pane goes: every tab of its stack, not only the visible
        // one, both when it tears off and when another window takes it.
        const tearOff = paneTearOffOf(payload.node);
        if (!tearOff) return;
        dragPayloadForApi = paneDragPayload(tearOff);
        tearOffMembers = tearOff.members;
        dragType = "pane";
    } else {
        if (await takenByAnotherWindow(payload.tabId)) return;
        dragPayloadForApi = { tabId: payload.tabId };
        dragType = "tab";
    }

    // Hoisted so the catch can release the session even when startCrossDrag
    // succeeded but a later step (TearOffBlock / drop) threw.
    let dragId: string | null = null;
    try {
        dragId = await api.startCrossDrag(dragType, src, workspace.oid, activeTabId, dragPayloadForApi);
        let targetWindow = await api.updateCrossDrag(dragId, cursorPoint.x, cursorPoint.y);
        // A window tab merges only onto another window's tab strip, which
        // that window's hook handles (tabdrag:merge-direct); released anywhere
        // else it tears off, as in Chrome. So the window under the cursor
        // doesn't decide for a tab, only for a pane.
        if (platform.tabsClearHitWindow && dragType === "tab") targetWindow = null;
        // A pane released over its own pane tears off here too (pane-self-release.ts).
        if (isSelfRelease(payload)) targetWindow = null;
        // The window it was dropped on claims the drop from its own `drop`
        // (foreign-drop.ts), which can land just after this dragend.
        else if (platform.retryWhenMaybeElsewhere && !targetWindow && maybeElsewhere) {
            await sleep(150);
            targetWindow = await api.updateCrossDrag(dragId, cursorPoint.x, cursorPoint.y);
        }

        if (targetWindow && targetWindow !== src) {
            // The pane is built again there from what is saved: what is not is asked about first, as before a tear-off.
            if (dragType === "pane" && !(await askBeforeMoving(tearOffMembers))) {
                await api.cancelCrossDrag(dragId);
                return;
            }
            await performCrossWindowDrop(dragType, dragPayloadForApi, workspace.oid, activeTabId);
            await api.completeCrossDrag(dragId, targetWindow, cursorPoint.x, cursorPoint.y);
        } else if (!targetWindow && !isTabHeldInWindow(payload)) {
            await performTearOff(dragType, dragPayloadForApi, tearOffMembers, workspace, activeTabId, cursorPoint.x, cursorPoint.y, sourceWindow, platform);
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
    source: Workspace,
    sourceTabId: string,
    screenX: number,
    screenY: number,
    sourceWindowLabel: string | null,
    platform: CrossWindowDragPlatform,
) {
    const api = getApi();
    const sourceWsId = source.oid;
    if (dragType === "pane" && payload.blockId) {
        // PANE → chromeless floating window (just the pane: no tab bar, no widget bar): tear-off-pane.ts.
        await tearOffPane({
            pane: { blockId: payload.blockId, members },
            sourceTabId,
            sourceWsId,
            screenX,
            screenY,
            ...platform.tearOffPaneOptions(sourceWindowLabel),
        });
    } else if (dragType === "tab" && payload.tabId) {
        if (!(await mayTearOff(payload.tabId))) return;
        // TAB → full workspace window (unchanged): tab bar + widgets.
        await tearOffTabToWindow(payload.tabId, source, (newWsId) =>
            platform.openTabTearOffWindow(api, newWsId, screenX, screenY)
        );
    }
}

export { CrossWindowDragMonitor };
