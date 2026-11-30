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
import { afterTwoFrames } from "@/app/util/after-two-frames";
import { paneClaimed, releasePaneFocus } from "@/util/link-focus";

export type SwarmPlace = "supervisor" | "broadcast";

/** The control a section place names, in the pane `root`: the fleet's supervise control, or the broadcast box. */
export function swarmPlaceElement(root: ParentNode, place: SwarmPlace): HTMLElement | null {
    if (place === "broadcast") return root.querySelector<HTMLElement>(".swarm-broadcast-dock textarea");
    return root.querySelector<HTMLElement>(".fa-user-shield")?.closest<HTMLElement>("button") ?? null;
}

/** Shows the place `section` names in pane `blockId`, or releases the link's claim when the pane has no such control
 *  now (the fleet toolbar shows only with agents). */
export function showSwarmPlace(blockId: string, place: SwarmPlace, focus: boolean): void {
    const root = document.querySelector<HTMLElement>(`[data-blockid="${CSS.escape(blockId)}"]`);
    const el = root ? swarmPlaceElement(root, place) : null;
    if (el) markPlace(el, { focus });
    else releasePaneFocus(blockId);
}

/** The pane reads `swarm:section` from its meta, once per ask, and only while a link's claim is live: a pane saved on a
 *  section by an older build carries it too, and that is no link. */
export function watchSwarmPlace(ctx: PaneTabHostContext): void {
    createEffect(
        on(
            () => ctx.meta()?.["swarm:section"],
            (section) => {
                if ((section !== "supervisor" && section !== "broadcast") || !paneClaimed(ctx.blockId)) return;
                const focus = untrack(ctx.meta)?.["deeplink:focus"] === true;
                void ctx.setMeta({ "swarm:section": null, "deeplink:focus": null });
                // After the list and its toolbar are drawn.
                afterTwoFrames(() => showSwarmPlace(ctx.blockId, section, focus));
            }
        )
    );
}
