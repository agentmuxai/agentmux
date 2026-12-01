// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Swarm's section places (docs/specs/SPEC_DEEP_LINK_FOCUS_2026_11_30.md step 7, D3): a link to the supervisor or
// the broadcast section is read by the pane, not dropped. Each names one control of the pane, shown as a link's place
// (place-mark.ts): scrolled to, marked, holding the pane's default focus so the filter does not take the caret, and
// focused on a person's own open. The broadcast box is itself a field: it is the place.

import { createEffect, on, untrack } from "solid-js";

import { markPlace } from "@/app/deeplinks/place-mark";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { paneClaimed, releasePaneFocus } from "@/util/link-focus";

export type SwarmPlace = "supervisor" | "broadcast";

/**
 * The control a section place names, in the pane `root`: the broadcast box; for the supervisor, the fleet's supervise
 * (Mode) control, which acts on the selection and so shows only once agents are selected, else the Select all that
 * selects them, the step before it.
 */
export function swarmPlaceElement(root: ParentNode, place: SwarmPlace): HTMLElement | null {
    if (place === "broadcast") return root.querySelector<HTMLElement>(".swarm-broadcast-dock textarea");
    // The toolbar's Mode button names itself (swarm-fleet-toolbar.tsx): an agent's row has a supervisor chip with the
    // same icon.
    const supervise = root.querySelector<HTMLElement>('[data-swarm-place="supervisor"]');
    return supervise ?? root.querySelector<HTMLElement>(".swarm-select-toggle__btn");
}

/** Shows the place `section` names in pane `blockId`, or releases the link's claim when the pane has no such control
 *  now (a fleet with no agents). */
export function showSwarmPlace(blockId: string, place: SwarmPlace, focus: boolean): void {
    const el = placeIn(blockId, place);
    if (el) markPlace(el, { focus });
    else releasePaneFocus(blockId);
}

function placeIn(blockId: string, place: SwarmPlace): HTMLElement | null {
    const root = document.querySelector<HTMLElement>(`[data-blockid="${CSS.escape(blockId)}"]`);
    return root ? swarmPlaceElement(root, place) : null;
}

/** Shows the place once the pane has drawn it: a new pane draws its list and the broadcast box after the agents are
 *  read, so it is looked for on each frame while the link's claim waits (at most the 2 s of D2). */
function showWhenDrawn(blockId: string, place: SwarmPlace, focus: boolean): void {
    if (placeIn(blockId, place) || !paneClaimed(blockId)) return showSwarmPlace(blockId, place, focus);
    requestAnimationFrame(() => showWhenDrawn(blockId, place, focus));
}

/** The pane reads `swarm:section` from its meta, once per ask, and only while a link's claim is live: a pane saved on a
 *  section by an older build carries it too, and that is no link. */
export function watchSwarmPlace(ctx: PaneTabHostContext): void {
    createEffect(
        on(
            () => ctx.meta()?.["swarm:section"],
            (section) => {
                if (section !== "supervisor" && section !== "broadcast") return;
                // Saved by an older build, with no link: cleared without a mark, so a later link to the same section is
                // a change the pane sees.
                if (!paneClaimed(ctx.blockId)) return void ctx.setMeta({ "swarm:section": null });
                const focus = untrack(ctx.meta)?.["deeplink:focus"] === true;
                void ctx.setMeta({ "swarm:section": null, "deeplink:focus": null });
                // After the list and its toolbar are drawn.
                requestAnimationFrame(() => showWhenDrawn(ctx.blockId, section, focus));
            }
        )
    );
}
