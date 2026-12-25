// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Open and Shutdown of an agent whose pane was closed, in the page's own copy, as the server does them. The
 * close leaves the agent running without a pane (tabs.ts marks it); Open brings it back as a tab, Shutdown stops it.
 */

import type { DemoStore } from "./answer";
import { addPaneTab, findPane } from "./pane-tabs";
import { AGENTS, type DemoStoryState, seedRuntime } from "./seed";
import { addToTab, tabFor } from "./tabs";

type Obj = Record<string, unknown>;
type Node = { id: string; data?: { blockId?: string }; children?: Node[] };
type Agent = (typeof AGENTS)[number];

export type AgentAnswer = { data: unknown; answer: "copy"; events?: Obj[] };

const agentId = (agent: Agent) => `demo-uid-${agent.slug}`;

function objectChanged(obj: Obj): Obj {
    return { event: "waveobj:update", data: { updatetype: "update", otype: obj.otype, oid: obj.oid, obj } };
}

function rowChanged(agent: Agent, story: DemoStoryState): Obj {
    return { event: `agentruntime:changed:${agentId(agent)}`, data: seedRuntime(story).find((r) => r.agent_id === agentId(agent)) };
}

function leaves(node?: Node): Node[] {
    if (!node) return [];
    return node.data ? [node] : (node.children ?? []).flatMap(leaves);
}

/** Puts the block back on screen in `tabId`: a tab of its first agent pane, else of any pane, else the only one. */
function place(store: DemoStore, tabId: string, blockId: string): Obj[] {
    const layout = store.get(`layout:${String(store.get(`tab:${tabId}`)?.layoutstate)}`);
    if (!layout) return [];
    const panes = leaves(layout.rootnode as Node | undefined);
    const isAgent = (id?: string) => (store.get(`block:${id}`)?.meta as Obj | undefined)?.view === "agent";
    const anchor = (panes.find((p) => isAgent(p.data?.blockId)) ?? panes[0])?.data?.blockId;
    if (anchor) addPaneTab(store, anchor, blockId);
    else store.put({ ...layout, rootnode: { id: `demo-node-${blockId}`, flexDirection: "row", size: 10, data: { blockId } }, version: Number(layout.version ?? 1) + 1 });
    return [objectChanged(store.get(`layout:${String(layout.oid)}`)!)];
}

function open(store: DemoStore, agent: Agent, namedTab: unknown): AgentAnswer {
    const tabId = tabFor(store, namedTab);
    const block = store.get(`block:${agent.blockId}`);
    if (!block) return { data: null, answer: "copy" };
    store.story.stopped = (store.story.stopped ?? []).filter((slug) => slug !== agent.slug);
    const shown = findPane(store, agent.blockId) !== null;
    const meta = { ...(block.meta as Obj), "agent:parked": false };
    const next = { ...block, meta, parentoref: shown ? block.parentoref : `tab:${tabId}`, version: Number(block.version ?? 1) + 1 };
    store.put(next);
    const events = [objectChanged(next), rowChanged(agent, store.story)];
    if (!shown) {
        const tab = addToTab(store, tabId, agent.blockId);
        if (tab) events.push({ event: "waveobj:update", data: tab });
        events.push(...place(store, tabId, agent.blockId));
    }
    return { data: { block_id: agent.blockId, tab_id: tabId }, answer: "copy", events };
}

/** The answer to an agent's Open or Shutdown, or null when the command is something else. */
export function answerAgents(command: string, data: Obj, store: DemoStore): AgentAnswer | null {
    if (command === "agent.open") {
        const agent = AGENTS.find((a) => agentId(a) === data.agent_id);
        return agent ? open(store, agent, data.tab_id) : null;
    }
    if (command !== "agentshutdownpreview" && command !== "agentshutdown") return null;
    const agent = AGENTS.find((a) => a.blockId === data.blockid);
    if (!agent) return null;
    // Nothing is at risk in the demo, so the app asks nothing more.
    if (command === "agentshutdownpreview") return { data: { working: false, claims: 0, crons_targeting: [] }, answer: "copy" };
    store.story.stopped = [...(store.story.stopped ?? []), agent.slug];
    const summary = { status: "quit", agent: agent.name, released_claims: 0, stopped_shells: 0, crons_targeting: [] };
    return { data: summary, answer: "copy", events: [rowChanged(agent, store.story)] };
}
