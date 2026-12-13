// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The pin layer: where the window's pinned pane is drawn while a tab that is not its own shows
// (docs/specs/SPEC_PIN_TRANSFORM_FACILITY_2026_12_02.md §9). The pane's one DOM node is moved into the slot here
// (`layoutModel.pinMount`; TileLayout.core.tsx `useLeafMount`), so it is never mounted twice. The slot takes the very box
// the pane's tile has in its own tab's layout: the tabs share one area, so the pane is at the same pixels in every tab.

import { resolveEffectiveViewType } from "@/app/block/block";
import { MOS } from "@/app/store/global";
import { pinnedPane } from "@/app/store/pin-state";
import { setThemeScopeActive } from "@/app/store/theme-scope";
import { getLayoutModelForTabById } from "@/layout/lib/layoutModelHooks";
import type { JSX } from "solid-js";
import { createEffect, createMemo, createSignal, onCleanup } from "solid-js";

/** The slot's own attribute: a press or the caret inside it is in the pinned pane, not in the tab that shows. */
export const PIN_SLOT_ATTR = "data-pin-slot";

/** Whether the pinned pane (node `nodeId` of its own tab) is drawn in the pin layer: its own tab is not on screen
 *  (`ownTabShown`: another tab shows, or its own is still hidden while it settles), or another pane of its own tab is
 *  maximized, which hides that tab's tiles and would hide the pinned pane with them. */
export function drawnInLayer(nodeId: string | null, ownTabShown: boolean, magnifiedNodeId: string | undefined): boolean {
    if (!nodeId) return false;
    if (!ownTabShown) return true;
    return !!magnifiedNodeId && magnifiedNodeId !== nodeId;
}

/** Whether window tab `tabId` is the pinned pane's own. That tab is always kept laid out, and is not skipped during a
 *  window resize (workspace.tsx): the other tabs draw the pane at the box this tab's layout gives it. */
export function holdsPinnedPane(tabId: string): boolean {
    return pinnedPane()?.tabId === tabId;
}

/** `tabShown(tabId)`: that window tab is the one on screen now, and nothing hides it. The reveal gate hides a tab shown
 *  for the first time while it settles: the pinned pane stays in the layer for that long, so it does not blink out
 *  when its own tab is the one coming in. */
export function PinLayer(props: { tabShown: (tabId: string) => boolean }): JSX.Element {
    const model = createMemo(() => {
        const pane = pinnedPane();
        return pane?.nodeId ? getLayoutModelForTabById(pane.tabId) : undefined;
    });
    const held = createMemo(() => {
        const pane = pinnedPane();
        const m = model();
        return !!pane && !!m && drawnInLayer(pane.nodeId, props.tabShown(pane.tabId), m.magnifiedNodeIdAtom());
    });
    const [slot, setSlot] = createSignal<HTMLDivElement>();

    // Hand the slot to the pane's own layout while the layer holds the pane, and take it back when it does not.
    createEffect(() => {
        const m = model();
        const nodeId = pinnedPane()?.nodeId;
        const el = slot();
        if (!m || !nodeId || !el || !held()) return;
        m.pinMount._set({ nodeId, el });
        onCleanup(() => {
            if (m.pinMount()?.el === el) m.pinMount._set(null);
        });
    });

    // The pinned pane is never maximized, from any control (layoutMagnify.ts).
    createEffect(() => {
        const m = model();
        const nodeId = pinnedPane()?.nodeId;
        if (!m || !nodeId) return;
        m.pinnedNodeId = nodeId;
        onCleanup(() => {
            if (m.pinnedNodeId === nodeId) m.pinnedNodeId = null;
        });
    });

    // The tile's own box in its tab's layout, to the pixel. Hidden with `visibility`, not `display: none`: the pane's
    // leaf is still in the slot for the moment it takes to leave, and `display: none` would put every list in it back at
    // the top before it does (a pinned agent pane then showed its first rows, not its latest).
    const box = createMemo<JSX.CSSProperties>(() => {
        const nodeId = pinnedPane()?.nodeId;
        const transform = nodeId ? (model()?.additionalProps()[nodeId]?.transform as JSX.CSSProperties | undefined) : undefined;
        const shown = held() && !!transform;
        return { ...transform, "pointer-events": shown ? "auto" : "none", visibility: shown ? undefined : "hidden" };
    });
    // A DOM pane drawn over the tab's own panes: a browser pane of that tab under it is cut away where the slot is
    // (pane-overlay-auto.ts). Not when the pinned pane shows a browser pane itself: the cut would open its own page too.
    const cutsBrowserPanes = createMemo(() => {
        const shown = pinnedPane()?.shownBlockId;
        const view = shown ? MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", shown))()?.meta?.["view"] : undefined;
        return held() && !!shown && resolveEffectiveViewType(typeof view === "string" ? view : "") !== "browser";
    });
    const minimized = createMemo(() => {
        const nodeId = pinnedPane()?.nodeId;
        return !!nodeId && (model()?.minimizedNodeIds().has(nodeId) ?? false);
    });

    // Over the tab that shows (its container is z-index 1), the size of the tabs' own layouts; only the slot takes the
    // pointer. Always in the document, with its slot hidden while it holds nothing: a slot that came and went with the
    // pin would take the pane's node out of the document with it for a moment.
    return (
        <div
            ref={(el) => setThemeScopeActive(el, true)}
            data-theme-scope
            class="tile-layout pin-layer"
            style={{ position: "absolute", inset: "0", "z-index": "2", "pointer-events": "none", "--gap-size-px": `${model()?.gapSizePx() ?? 0}px` }}
        >
            <div
                ref={setSlot}
                class="tile-node pin-slot"
                classList={{ "tile-minimized": minimized() }}
                style={box()}
                data-pane-overlay={cutsBrowserPanes() ? "" : undefined}
                {...{ [PIN_SLOT_ATTR]: "" }}
            />
        </div>
    );
}
