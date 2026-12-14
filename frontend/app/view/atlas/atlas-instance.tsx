// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An Atlas pane's instance, loaded with the first one (atlas.tsx). It reads the Swarm's own model, so the map and
// the list agree and no second data path exists.

import { attentionMemo } from "@/app/attention/attention";
import type { PaneTabHostContext, PaneTabInstance } from "@/app/store/pane-tab-registry";
import { SwarmViewModel } from "../swarm/swarm-model";
import { AtlasView } from "./atlas-view";
import { useAtlasData, type AtlasData } from "./atlas-model";
import { useAtlasSharePublish } from "./atlas-share";

/**
 * What the map draws, held still while its window is hidden (attention.ts): the graph, its agents and machines and
 * the message lines are read for looking at, so a change nobody can see costs no layout and no DOM, and the first
 * look after the window returns is current. `shared` is not held: it is what another person is sent
 * (`useAtlasSharePublish`), and stays current whether or not this window is seen.
 */
export function heldWhileHidden(data: AtlasData): AtlasData {
    return {
        ...data,
        graph: attentionMemo(data.graph),
        agents: attentionMemo(data.agents),
        machines: attentionMemo(data.machines),
        flows: attentionMemo(data.flows),
    };
}

export function create(ctx: PaneTabHostContext): PaneTabInstance {
    const model = new SwarmViewModel(ctx.blockId);
    const data = useAtlasData(model, ctx);
    useAtlasSharePublish(data.shared);
    return {
        component: () => <AtlasView data={heldWhileHidden(data)} ctx={ctx} />,
        liveTitle: () => ({ text: "Atlas" }),
        dispose: () => model.dispose(),
    };
}
