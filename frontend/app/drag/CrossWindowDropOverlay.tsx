// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * CrossWindowDropOverlay
 *
 * Renders a full-window overlay when a cross-window drag is hovering
 * over this window. Shows a visual indicator that a drop will be accepted.
 *
 * Listens for "cross-drag-update" and "cross-drag-end" host events.
 * Only visible when this window is the target of an active cross-drag.
 */

import { atoms, getApi } from "@/store/global";
import { redockFloaterPane } from "@/app/workspace/floater-panes";
import { deleteLayoutModelForTab } from "@/layout/index";
import { Logger } from "@/util/logger";
import { createSignal, onCleanup, onMount, Show } from "solid-js";
import type { JSX } from "solid-js";
import "./cross-window-drop-overlay.scss";
import { t } from "@/app/i18n/i18n";

interface CrossDragUpdateEvent {
    dragId: string;
    dragType: "pane" | "tab";
    payload: { blockId?: string; tabId?: string; members?: string[] };
    targetWindow: string | null;
    sourceWindow: string;
    screenX: number;
    screenY: number;
}

interface CrossDragEndEvent {
    dragId: string;
    result: "drop" | "tearoff" | "cancel";
    targetWindow: string | null;
    sourceWindow: string;
    dragType: "pane" | "tab";
    payload: { blockId?: string; tabId?: string; members?: string[] };
    sourceWorkspaceId: string;
    sourceTabId: string;
}

function CrossWindowDropOverlay(): JSX.Element {
    const [isTarget, setIsTarget] = createSignal(false);
    const [dragType, setDragType] = createSignal<"pane" | "tab" | null>(null);
    const [windowLabel, setWindowLabel] = createSignal<string | null>(null);

    onMount(async () => {
        const label = await getApi().getWindowLabel();
        setWindowLabel(label);
    });

    // Set up event listeners once we have the window label
    const setupListeners = () => {
        const wl = windowLabel();
        if (!wl) return;

        const api = getApi();
        Logger.debug("dnd:overlay", "CrossWindowDropOverlay listening for events", { windowLabel: wl });

        let unlistenUpdate: (() => void) | null = null;
        let unlistenEnd: (() => void) | null = null;
        let unlistenStart: (() => void) | null = null;

        // The host hands listeners the payload itself (platform/ipc.ts
        // `listenEvent`), not an `{ payload }` wrapper.
        api.listen<CrossDragUpdateEvent>("cross-drag-update", (data) => {
            // Only a pane drops on a window's body; a tab merges only onto its strip.
            if (data.targetWindow === wl && data.sourceWindow !== wl && data.dragType !== "tab") {
                setIsTarget(true);
                setDragType(data.dragType);
            } else {
                setIsTarget(false);
                setDragType(null);
            }
        }).then((fn) => { unlistenUpdate = fn; });

        api.listen<CrossDragEndEvent>("cross-drag-end", (data) => {
            Logger.info("dnd:overlay", "cross-drag ended", { dragId: data.dragId, result: data.result, targetWindow: data.targetWindow });
            setIsTarget(false);
            setDragType(null);

            // Handle drop onto this window: move the item into our active workspace/tab
            if (data.result === "drop" && data.targetWindow === wl) {
                const myWsId = atoms.workspace()?.oid;
                const myActiveTabId = atoms.activeTabId();
                if (!myWsId || !myActiveTabId) {
                    Logger.warn("dnd:overlay", "cross-window drop: no active workspace/tab", { myWsId, myActiveTabId });
                    return;
                }

                if (data.dragType === "pane" && data.payload.blockId && data.sourceTabId !== myActiveTabId) {
                    Logger.info("dnd:overlay", "cross-window drop: moving pane into this window", {
                        blockId: data.payload.blockId,
                        sourceTabId: data.sourceTabId,
                        destTabId: myActiveTabId,
                    });
                    // RedockFloatingPane, not MoveBlockToTab: the layouts live
                    // in the windows, and only the redock queues the leaf for
                    // this tab and the source tab's delete. A bare block move
                    // left the pane drawn in neither window.
                    // The whole pane: every tab it holds, in order, the visible one still visible.
                    const members = data.payload.members ?? [data.payload.blockId];
                    redockFloaterPane(
                        { blockId: members[0], members, activeBlockId: data.payload.blockId },
                        { tabId: data.sourceTabId, workspaceId: data.sourceWorkspaceId },
                        { tabId: myActiveTabId, workspaceId: myWsId },
                    ).catch((e) => {
                        Logger.error("dnd:overlay", "RedockFloatingPane failed", { error: String(e) });
                    });
                }
                // A window tab is never moved here: it merges only onto this
                // window's tab strip, through the strip's own merge (the
                // hooks' tabdrag:merge-direct, or a Linux strip drop), and
                // anywhere else it tears off, as in Chrome.
            }

            // Source window: clean up the LayoutModel for a tab that was successfully dragged out.
            // The model lives in this window's layoutModelMap; the destination window has no model to clean.
            if (data.result === "drop" && data.sourceWindow === wl && data.targetWindow !== wl) {
                if (data.dragType === "tab" && data.payload.tabId) {
                    deleteLayoutModelForTab(data.payload.tabId);
                }
            }
        }).then((fn) => { unlistenEnd = fn; });

        api.listen("cross-drag-start", () => {
            setIsTarget(false);
            setDragType(null);
        }).then((fn) => { unlistenStart = fn; });

        onCleanup(() => {
            unlistenUpdate?.();
            unlistenEnd?.();
            unlistenStart?.();
        });
    };

    // Run setup once window label is available
    onMount(() => {
        // Poll until label is set (it's set async in onMount above)
        const interval = setInterval(() => {
            if (windowLabel()) {
                clearInterval(interval);
                setupListeners();
            }
        }, 10);
        onCleanup(() => clearInterval(interval));
    });

    return (
        <Show when={isTarget()}>
            <div class="cross-drag-overlay">
                <div class="cross-drag-overlay-content">
                    <i class={dragType() === "tab" ? "fa fa-window-maximize" : "fa fa-th-large"} />
                    <span>{dragType() === "tab" ? t("crossWindowDrop.tab") : t("crossWindowDrop.pane")}</span>
                </div>
            </div>
        </Show>
    );
}

export { CrossWindowDropOverlay };
