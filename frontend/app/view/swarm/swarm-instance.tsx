// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Swarm pane's instance, loaded with the first one (swarm.tsx).

import { createEffect } from "solid-js";
import { movedMeta } from "@/app/store/pane-sections";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { endBroadcastDraft } from "./swarm-broadcast";
import { SwarmViewModel } from "./swarm-model";
import { SWARM_TITLE } from "./swarm-section";
import { SwarmView } from "./swarm-root";
import type { SwarmFilterFocus } from "./swarm-filter-bar";
import { watchSwarmPlace } from "./swarm-place";
import { createSignalAtom } from "@/util/util";

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const model = new SwarmViewModel(ctx.blockId);
    // A saved Swarm that was on its Kanban section becomes the Kanban pane (the board left the Swarm,
    // #9670). Its `kanban:*` meta is the same block's, so lanes and collapsed columns carry over.
    createEffect(() => {
        const meta = ctx.meta();
        const moved = meta ? movedMeta(meta) : meta;
        // Only a move to another pane is written back: a Fleet-named pane stays as saved.
        if (meta && moved !== meta && moved?.view !== "swarm") void ctx.setMeta({ view: moved?.view, "swarm:section": null });
    });
    // A link to the supervisor or broadcast section shows that control (swarm-place.ts).
    watchSwarmPlace(ctx);
    // Find in pane (Ctrl/Cmd+F) is the filter: opening the find "bar" puts the focus in its box,
    // and the bar is always there, so it closes again at once (swarm-filter-bar.tsx).
    let filterBox: SwarmFilterFocus | undefined;
    const find = createSignalAtom(false);
    createEffect(() => {
        if (find()) {
            filterBox?.focus();
            find._set(false);
        }
    });
    const searchAtoms: SearchAtoms = {
        searchValue: createSignalAtom(""),
        resultsIndex: createSignalAtom(0),
        resultsCount: createSignalAtom(0),
        isOpen: find,
    };
    return {
        component: () => <SwarmView model={model} ctx={ctx} filterFocusRef={(focus) => (filterBox = focus)} />,
        search: () => searchAtoms,
        liveTitle: () => ({ text: SWARM_TITLE }),
        dispose: () => {
            endBroadcastDraft(model);
            model.dispose();
        },
    };
}
