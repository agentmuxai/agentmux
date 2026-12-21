// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Atlas map as it is handed on to another person (docs/specs/SPEC_PEOPLE_2026_12_07.md §3.2, §4.2). A shared map
 * holds names, states and the lines between them, and nothing else: no summary line, tool, tokens, spend, account,
 * container, pane or runtime id, and no task or flow text. `redactAtlasGraph` makes that snapshot from the map this
 * pane draws, and `useAtlasSharePublish` reports it to srv, which keeps it and shows each person only what
 * `people_may` says they may read (crates/srv/src/server/people_atlas.rs). Nothing here decides who may see what.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { SharedAtlas } from "@/types/rpc/SharedAtlas";
import { createEffect, onCleanup, type Accessor } from "solid-js";
import type { AtlasGraph } from "./atlas-graph";

/** The ref of one agent, by its uid; one host, by its machine key (a grant's `ref`, with kind `atlas`; `*` is the whole map). */
export const agentRef = (id: string): string => `agent:${id}`;
export const hostRef = (key: string): string => `host:${key}`;

/**
 * The map with everything but names, states and lines taken out. A stopped agent stays an agent, and a container
 * that no agent uses is left out. An agent of another computer has no ref: its id is not stable, so only a grant of
 * the whole map or of its host shows it.
 */
export function redactAtlasGraph(graph: AtlasGraph): SharedAtlas {
    const atlas: SharedAtlas = { hosts: [], agents: [], edges: [] };
    for (const region of graph.regions) {
        const host = hostRef(region.key);
        atlas.hosts.push({ ref: host, title: region.title, platform: region.platform ?? undefined, stale: region.stale });
        for (const a of [...region.shown, ...region.folded]) {
            atlas.agents.push({ ref: !a.remote && a.agentId ? agentRef(a.agentId) : undefined, key: a.key, name: a.name, state: a.state, host });
        }
    }
    atlas.edges = [...graph.edges, ...graph.alsoEdges].map((e) => ({ from: e.from, to: e.to, kind: e.kind }));
    return atlas;
}


/** The shortest gap between two reports after changes, and how often an unchanged map is reported again (its age on show). */
export const PUBLISH_MIN_GAP_MS = 2000;
export const PUBLISH_HEARTBEAT_MS = 60_000;

/** Whether two copies of the map say the same: a change the copy drops (tokens, a summary line, a tool) is no change. */
export function sameSharedAtlas(a: SharedAtlas, b: SharedAtlas): boolean {
    return JSON.stringify(a) === JSON.stringify(b);
}

/**
 * Reports the map to srv while this pane is open: the first at once, then after a change at most once every
 * `PUBLISH_MIN_GAP_MS` (a map that never stops changing is still reported, not held back), and every minute
 * otherwise, so the age a person sees is how long ago this pane last had the map, not how long it has been unchanged.
 */
export function useAtlasSharePublish(shared: Accessor<SharedAtlas>): void {
    let latest: SharedAtlas | null = null;
    let lastSentAt = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const send = () => {
        if (timer !== undefined) clearTimeout(timer);
        timer = undefined;
        if (!latest) return;
        lastSentAt = Date.now();
        void RpcApi.PeopleAtlasPublishCommand(TabRpcClient, { atlas: latest }).catch(() => {});
    };
    createEffect(() => {
        latest = shared();
        if (timer === undefined) timer = setTimeout(send, Math.max(0, lastSentAt + PUBLISH_MIN_GAP_MS - Date.now()));
    });
    const beat = setInterval(send, PUBLISH_HEARTBEAT_MS);
    onCleanup(() => {
        clearTimeout(timer);
        clearInterval(beat);
    });
}
