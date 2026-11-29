// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getApi } from "@/store/global";
import { isWindows } from "@/util/platformutil";
import { fireAndForget } from "@/util/util";

/** DropDirection.Center: the floater joins the hovered pane's tabs (types.ts; the host's `dir` 8). */
const CENTER = 8;

/** How see-through the dragged floater is while a drop is shown under it, so the guide or the header's flash shows through. */
const FLOATER_FADE = 0.45;

/**
 * Subscribe to the host's `floating-redock:hover-state` event so this window shows where a floater would land
 * when it is dragged over it. The host computes the target window via the same Z-order walk
 * `resolve_window_at_cursor` uses (with the dragged floater excluded) and emits this event on every mousemove
 * update; the payload includes the cursor position in the host's screen coordinates.
 *
 * Each window's renderer runs this in its own JS context. When the event targets our window (no dwell: the
 * guides show at once, and the floater docks only where the pointer is on one):
 *   1. Convert the cursor to client CSS px (DPR + `window.screenX/Y`).
 *   2. Hand the pointer to the layout as it takes a tab pill dragged in from another window tab
 *      (pillPlacement.ts): the same landing guides, ghost and live reflow a pane move shows. The floater is a
 *      pane that is in no pane of this layout, so it is placed by a stand-in, as that tab is.
 *   3. Keep the drop that is shown as the host's target (`setFloatingRedockTarget`): the pane it is beside and
 *      the direction, which the floater passes to `RedockFloatingPane` on release. With no guide under the pointer
 *      the host holds no target and the floater stays floating. Where the pointer is on a pane's
 *      header the floater would join that pane's tabs, and the header takes the same flash a tab dragged onto it
 *      takes (`pane-header--foreign-hover`); over a body, off the guides, there is neither a drop nor a flash.
 *   4. While a drop is shown (a guide or a header under the pointer) the floater's own window is made see-through, so
 *      the guide shows through it; off the guides it is opaque again.
 */
export function installFloatingRedockHoverListener(): void {
    const myLabel = new URLSearchParams(window.location.search).get("windowLabel") || "main";

    // The layout this window is showing the drop in, while it is.
    let placing: import("@/layout/lib/layoutModel").LayoutModel | null = null;
    // The header of the pane the floater would join, flashing.
    let joinHeader: HTMLElement | null = null;
    // The target the host holds for this window: only while a guide is under the pointer.
    let storedKey: string | null = null;

    const store = (blockId: string | null, dir: number | null) => {
        const key = blockId == null ? null : `${blockId}:${dir}`;
        // This runs on every preview sample: an IPC per heartbeat for a target already held, or to clear one
        // that was never set, would be pure waste.
        if (key === storedKey) return;
        storedKey = key;
        // Clear the stored ghost state for this window so a stale direction cannot bleed into the next drop.
        fireAndForget(async () => {
            await getApi().windows.setFloatingRedockTarget(myLabel, blockId, dir);
        });
    };
    // The floater whose window this window has faded, while it is: it stands over the drop it shows.
    let fadedFloater: string | null = null;
    const fade = (floater: string | null) => {
        if (floater === fadedFloater) return;
        const prev = fadedFloater;
        fadedFloater = floater;
        const set = (label: string, opacity: number) =>
            fireAndForget(async () => {
                await getApi().setWindowOpacity(label, opacity);
            });
        if (prev) set(prev, 1);
        if (floater) set(floater, FLOATER_FADE);
    };
    const unflashJoin = () => {
        joinHeader?.classList.remove("pane-header--foreign-hover");
        joinHeader = null;
    };

    fireAndForget(async () => {
        const { getLayoutModelForStaticTab } = await import("@/layout/index");
        const { beginPillPlacement, endPillPlacement, followPill } = await import("@/layout/lib/pillPlacement");
        const { pillDragIn } = await import("@/layout/lib/pillDragState");

        const takeDown = () => {
            unflashJoin();
            fade(null);
            if (placing) {
                endPillPlacement(placing);
                placing = null;
            }
            store(null, null);
        };

        await getApi().listen<{
            target_label: string | null;
            source_label?: string;
            cursor_x?: number;
            cursor_y?: number;
        }>("floating-redock:hover-state", (payload) => {
            const newTarget = payload?.target_label ?? null;
            const cursorX = payload?.cursor_x;
            const cursorY = payload?.cursor_y;
            // The broadcast cursor is in the host's coordinate space: physical px on Windows (divide by DPR to get
            // CSS px), DIP on macOS/Linux (already CSS px, no divide). Inverse of the sender's posScale() in
            // floating-pane-workspace.tsx. Without this the drop lands wrong on a Retina display.
            const invScale = isWindows() ? window.devicePixelRatio || 1 : 1;
            // A teardown broadcast (`clear_floating_redock_hover`) carries a null target and no cursor.
            if (!payload || newTarget !== myLabel || typeof cursorX !== "number" || typeof cursorY !== "number") {
                takeDown();
                return;
            }
            const model = getLayoutModelForStaticTab();
            if (!model) {
                takeDown();
                return;
            }
            // A window with no pane has no guide to show: the floater docks into it whole.
            if (!model.treeState.rootNode) {
                takeDown();
                store("", CENTER);
                return;
            }
            const container = model.displayContainerRef?.current;
            if (!container) {
                takeDown();
                return;
            }
            const client = { x: cursorX / invScale - window.screenX, y: cursorY / invScale - window.screenY };
            const box = container.getBoundingClientRect();
            const offset = { x: client.x - box.x, y: client.y - box.y };
            // Outside the layout (the tab bar, a margin): nothing is dropped there.
            if (offset.x < 0 || offset.y < 0 || offset.x > box.width || offset.y > box.height) {
                takeDown();
                return;
            }
            if (placing && placing !== model) takeDown();
            // The floater stands in as the label of its window: it is in no pane of this layout.
            if (pillDragIn(model)) followPill(model, client);
            else beginPillPlacement(model, `floater:${payload.source_label ?? ""}`, client);
            const pill = pillDragIn(model);
            if (pill) {
                // A place zone: the drop shown is the one a release makes.
                unflashJoin();
                placing = model;
                const armedDrop = pill.armed;
                const leaf = armedDrop && model.leafs().find((l) => l.id === armedDrop.targetId);
                const blockId = leaf?.data?.blockId;
                // Over a guide the floater turns see-through so the guide shows; anywhere else it stays as it is.
                if (armedDrop && blockId) {
                    store(blockId, armedDrop.direction);
                    fade(payload.source_label ?? null);
                } else {
                    store(null, null);
                    fade(null);
                }
                return;
            }
            // Not a place zone: the floater joins a pane's tabs only over that pane's header. Anywhere else on a body
            // there is no guide to dock by, so no target is held and no header flashes: the floater stays floating.
            placing = null;
            const hit = model.leafs().find((l) => {
                const rect = model.getNodeRectById(l.id);
                return !!rect && offset.x >= rect.left && offset.x <= rect.left + rect.width && offset.y >= rect.top && offset.y <= rect.top + rect.height;
            });
            const blockId = hit?.data?.blockId;
            if (!blockId) {
                takeDown();
                return;
            }
            const header = container.querySelector<HTMLElement>(`[data-blockid="${blockId}"] [data-role="block-header"]`);
            const band = header?.getBoundingClientRect();
            if (!header || !band || client.x < band.left || client.x > band.right || client.y < band.top || client.y > band.bottom) {
                takeDown();
                return;
            }
            if (header !== joinHeader) {
                unflashJoin();
                header?.classList.add("pane-header--foreign-hover");
                joinHeader = header;
            }
            store(blockId, CENTER);
            // The header's flash is under the floater's own header: let it show through.
            fade(payload.source_label ?? null);
        });
    });
}
