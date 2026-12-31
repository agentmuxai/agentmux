// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Swarm's one list of agents, with what sits above it: the Filter, the Broadcast input and the
// selection's row. It is rendered once: nothing above it ever replaces the rows' elements, so a press
// is never lost because the pressed element was replaced before release (#5208).

import { attentionLevel, onAttention, WATCHING_SLOWDOWN } from "@/app/attention/attention";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { MOS, atoms } from "@/app/store/global";
import { awaitsBrowserAnswer, isAwaitingUser } from "@/app/store/swarm-line";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { selectTrace } from "@/app/util/select-trace";
import { createFrameMemo } from "@/util/frame-memo";
import { getLayoutModelForTabById } from "@/layout/lib/layoutModelHooks";
import { Tag } from "@/app/element/ui";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import { For, Show, createEffect, createMemo, createSignal, onCleanup, type Accessor, type JSX } from "solid-js";
import { phaseToDisplayStatus } from "./swarm-display-status";
import { closedSecondPanes, paneIdentity } from "./swarm-duplicate-panes";
import { remoteAgentKey } from "./swarm-fleet-targets";
import { lastActiveMs } from "./swarm-last-active";
import { collectClearableRows, type AgentTreeNode, type SwarmViewModel } from "./swarm-model";
import type { SwarmOrderItem } from "./swarm-order";
import { useSwarmOrder } from "./swarm-order-hold";
import { LOCAL_PART_ID, localPartLabel, partsByOrigin } from "./swarm-origin-parts";
import { stableAgentTree } from "./swarm-node-identity";
import { NeedsNewerNotes } from "./swarm-needs-newer";
import { remoteChip, remoteRows, remoteSections, type RemoteRow } from "./swarm-remote";
import { stableRemoteRows } from "./swarm-remote-identity";
import { agentsWithoutRow } from "./swarm-runtime";
import { openAgentInActiveTab, sharedAgentRuntime, startAgent } from "@/app/store/agent-runtime-live";
import { SwarmGroupByControl, SwarmSeatList, useSwarmSeats } from "./swarm-seats";
import { SwarmSelectToggle } from "./swarm-select-toggle";
import { BroadcastDock } from "./swarm-broadcast";
import { FleetResultPanel, SuperviseActions } from "./swarm-fleet-toolbar";
import { MoveRunPanel } from "./swarm-move-panel";
import { SwarmFilterBar, SwarmFilterEmpty, type SwarmFilterFocus } from "./swarm-filter-bar";
import { useSwarmFilter, type SwarmFilterState } from "./swarm-filter-state";
import { chipStatus } from "./swarm-status-chip";
import { StoppedAgents } from "./swarm-stopped-agents";
import { AgentRowHost, RemoteAgentRowHost, agentRowKey, focusedActiveBlockId } from "./swarm-view";

/** The agents the Swarm lists, derived once for the list and for the actions above it. */
export interface SwarmAgents {
    /** This instance's agents (the tree). */
    tree: Accessor<AgentTreeNode[]>;
    /** The tree's rows, each with the key the list orders and finds it by. */
    keyedRows: Accessor<(readonly [string, AgentTreeNode])[]>;
    rowsByKey: Accessor<Map<string, AgentTreeNode>>;
    /** Other instances' agents. */
    remote: Accessor<RemoteRow[]>;
    remoteByKey: Accessor<Map<string, RemoteRow>>;
    /** Completed rows "Clear completed" would dismiss. */
    clearableCount: Accessor<number>;
    /** Created agents the list has no row for: stopped, or running with no pane (store/agent-runtime.ts). */
    stopped: Accessor<AgentRuntime[]>;
    /** Everything a checkbox can select: this instance's agents, then the remote ones not gone
     *  stale. Select all and the selection both follow it. */
    selectableKeys: Accessor<string[]>;
    /** `selectableKeys` the filter shows: what Select all selects (all of them with no filter). */
    shownSelectableKeys: Accessor<string[]>;
    /** The filter bar's state (swarm-filter-state.ts). */
    filter: SwarmFilterState;
}

/** The list's rows, and the blocks left out of them: an agent's closed second pane (swarm-duplicate-panes.ts). */
interface Listing {
    rows: AgentTreeNode[];
    hidden: ReadonlySet<string>;
}

const NOTHING_LISTED: Listing = { rows: [], hidden: new Set() };

function oneRowPerAgent(rows: AgentTreeNode[]): Listing {
    const hidden = closedSecondPanes(
        rows.flatMap((n) =>
            n.blockId ? [paneIdentity(n.blockId, MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", n.blockId))()?.meta)] : []
        )
    );
    return { rows: hidden.size === 0 ? rows : rows.filter((n) => !n.blockId || !hidden.has(n.blockId)), hidden };
}

export function useSwarmAgents(model: SwarmViewModel, ctx: PaneTabHostContext): SwarmAgents {
    // A Swarm pane nobody can see (another window tab, or a pane tab behind its
    // siblings) keeps its last list and rebuilds once when it is shown: every
    // agent event rebuilt every Swarm pane in the window, hidden ones included
    // (150 to 380 rebuilds a minute across four panes in one busy window). A visible pane
    // rebuilds at most once a frame: a burst of agent events (a broadcast starting a turn on
    // many agents) used to rebuild once per event, 161 times in one measured minute.
    let last: Listing = NOTHING_LISTED;
    let builtOnce = false;
    let lastBuildAt = 0;
    let watchedTimer: ReturnType<typeof setTimeout> | null = null;
    const [wake, setWake] = createSignal(0);
    onCleanup(() => {
        if (watchedTimer) clearTimeout(watchedTimer);
    });
    // A watched window (visible but not in use) still follows the list, at a slower rebuild rate instead of
    // freezing; `away` and a pane nobody can see keep the last list and refresh once when visible again.
    const WATCHING_REBUILD_MS = 250 * WATCHING_SLOWDOWN;
    const [attention, setAttention] = createSignal(attentionLevel());
    onCleanup(onAttention((next) => setAttention(next)));
    const listing = createFrameMemo<Listing>(() => {
        wake();
        if (ctx.visibility() !== "active" || attention() === "away") return last;
        const now = Date.now();
        if (builtOnce && attention() === "watching" && now - lastBuildAt < WATCHING_REBUILD_MS) {
            if (!watchedTimer) {
                watchedTimer = setTimeout(() => {
                    watchedTimer = null;
                    setWake((n) => n + 1);
                }, WATCHING_REBUILD_MS - (now - lastBuildAt));
            }
            return last;
        }
        const built = oneRowPerAgent(model.buildTree());
        // A rebuild for one agent's event leaves every other row's node object alone, so those rows
        // do not re-run their memos and effects on each frame while panes stream (swarm-node-identity.ts, #49720).
        last = { rows: stableAgentTree(last.rows, built.rows), hidden: built.hidden };
        builtOnce = true;
        lastBuildAt = now;
        selectTrace.rebuilt();
        return last;
    });
    const tree = createMemo(() => listing().rows);
    // The list is keyed by block id, so a rebuild with the same agents updates the
    // rows in place; only an agent joining or leaving adds or removes a row.
    const keyedRows = createMemo(() => {
        const seen = new Map<string, number>();
        return tree().map((n) => {
            const base = agentRowKey(n);
            const count = (seen.get(base) ?? 0) + 1;
            seen.set(base, count);
            return [count === 1 ? base : `${base}#${count}`, n] as const;
        });
    });
    const rowsByKey = createMemo(() => new Map(keyedRows()));
    const clearableCount = createMemo(() => collectClearableRows(tree()).length);
    // Like the listing: a pane nobody can see keeps its last rows, and a row that shows the same keeps its object.
    const remote = createMemo<RemoteRow[]>((last) => {
        if (ctx.visibility() !== "active" || attention() === "away") return last;
        return stableRemoteRows(last, remoteRows(remoteSections(model.otherInstancesAtom())));
    }, []);
    const remoteByKey = createMemo(
        () => new Map(remote().map((r) => [remoteAgentKey(r.section, r.agent), r] as const))
    );
    const localKeys = createMemo(() => tree().flatMap((n) => (n.blockId ? [n.blockId] : [])));
    // Every created agent's runtime state, for the ones with no pane (store/agent-runtime.ts).
    const runtime = sharedAgentRuntime();
    // srv's record of a running agent can name its closed second pane (the record follows the newest pane and
    // stays on it after srv closes it), and that agent has a row: its hidden pane counts as listed.
    const stopped = createMemo(() => agentsWithoutRow(runtime.rows(), new Set([...localKeys(), ...listing().hidden])));
    const selectableKeys = createMemo(() => [
        ...localKeys(),
        ...remote().flatMap((r) => (r.section.stale ? [] : [remoteAgentKey(r.section, r.agent)])),
    ]);
    const filter = useSwarmFilter(model, ctx, { keyedRows, remote, stopped });
    const shownSelectableKeys = createMemo(() => {
        const shown = filter.shown();
        return shown ? selectableKeys().filter((key) => shown.has(key)) : selectableKeys();
    });
    // An agent that leaves the list leaves the selection, so the toolbar never
    // counts one no checkbox shows (docs/specs/SPEC_SWARM_REFINEMENTS_2026_10_17.md §2).
    createEffect(() => {
        if (!model.loadingAtom()) model.pruneSelection(localKeys());
    });
    return { tree, keyedRows, rowsByKey, remote, remoteByKey, clearableCount, stopped, selectableKeys, shownSelectableKeys, filter };
}

type OriginPartData = ReturnType<typeof partsByOrigin>[number];

/** One host's or channel's part of the list: its heading once the list is labelled, its rows, and (this machine's) the stopped agents. */
function OriginPart(props: {
    id: string;
    part: OriginPartData | undefined;
    labelled: boolean;
    seats: ReturnType<typeof useSwarmSeats>;
    agents: SwarmAgents;
    focusedBlockId: Accessor<string | null>;
    model: SwarmViewModel;
}): JSX.Element {
    const { rowsByKey, remoteByKey, remote, tree, filter } = props.agents;
    return (
        <>
            <Show when={props.labelled}>
                <div class="swarm-origin-heading" role="heading" aria-level={2} data-origin={props.id}>
                    <span class="swarm-origin-heading__label">{props.part?.label}</span>
                    <span class="swarm-origin-heading__count">{props.part?.keys.length}</span>
                    <For each={props.part?.tags}>{(tag) => <Tag size="xs">{tag}</Tag>}</For>
                </div>
            </Show>
            <SwarmSeatList seats={props.seats} order={() => props.part?.keys ?? []}>
                {(key) =>
                    // Which kind of row it is comes from the maps the rows are read from. A key in
                    // neither (the agent just left) has no row to show.
                    rowsByKey().has(key) ? (
                        <AgentRowHost rowKey={key} rows={rowsByKey} focusedBlockId={props.focusedBlockId} model={props.model} />
                    ) : remoteByKey().has(key) ? (
                        <RemoteAgentRowHost rowKey={key} rows={remoteByKey} model={props.model} underHeading={props.labelled} />
                    ) : null
                }
            </SwarmSeatList>
            <Show when={props.id === LOCAL_PART_ID}>
                <StoppedAgents
                    agents={filter.stopped}
                    hasLive={() => tree().length > 0 || remote().length > 0}
                    onOpen={openAgentInActiveTab}
                    onStart={startAgent}
                />
            </Show>
        </>
    );
}

/** What the order is settled from: one item per row, this instance's and the other instances'. */
function orderItems(rows: (readonly [string, AgentTreeNode])[], remote: RemoteRow[]): SwarmOrderItem[] {
    return [
        ...rows.map(([key, n]): SwarmOrderItem => {
            const meta = n.blockId ? MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", n.blockId))()?.meta : undefined;
            const status = phaseToDisplayStatus(n.blockId, n.agentStatus);
            return {
                key,
                remote: false,
                working: chipStatus(status, isAwaitingUser(meta, n.agentStatus), awaitsBrowserAnswer(meta, n.agentStatus)) !== "idle",
                lastActive: lastActiveMs(meta),
                name: n.agentName,
            };
        }),
        ...remote.map((r): SwarmOrderItem => ({
            key: remoteAgentKey(r.section, r.agent),
            remote: true,
            working: remoteChip(r.agent.status, r.section.stale)?.status === "working",
            lastActive: 0,
            name: r.agent.name,
        })),
    ];
}

/** Under the Filter: the Broadcast input (it sends to the selection ticked in the list below), what the last Broadcast, Stop or mode change did, and the selection's row. */
function SwarmListHead(props: { model: SwarmViewModel; agents: SwarmAgents; seats: ReturnType<typeof useSwarmSeats> }): JSX.Element {
    const { model } = props;
    return (
        <>
            <BroadcastDock model={model} agents={props.agents} />
            <FleetResultPanel model={model} quietWhenClean />
            <MoveRunPanel />
            {/* Select all / none, what acts on the selection (once there is one), and Group by. Each pads itself, so a row with none takes no room. */}
            <div class="swarm-list-tools">
                <SwarmSelectToggle model={model} ids={props.agents.shownSelectableKeys} />
                <Show when={model.selectedBlockIdsAtom().size > 0}>
                    {/* Outside the tree's own Show: agents on other instances can be selected when this
                        instance has none, and these are what act on them. */}
                    <SuperviseActions model={model} allBlockIds={props.agents.shownSelectableKeys} />
                </Show>
                <SwarmGroupByControl seats={props.seats} />
            </div>
        </>
    );
}

export function SwarmAgentList(props: {
    model: SwarmViewModel;
    ctx: PaneTabHostContext;
    agents: SwarmAgents;
    /** Gets the filter box's focus handle, for the pane's Find. */
    filterFocusRef?: (focus: SwarmFilterFocus) => void;
}): JSX.Element {
    const model = props.model;
    const { keyedRows, rowsByKey, remote, remoteByKey, tree } = props.agents;
    const zoomFactor = createMemo(() => paneZoom(props.ctx.blockId, props.ctx.meta()));
    // The order the rows are shown in: working agents first, the rest by last activity
    // (swarm-order.ts). A change waits, and waits longer while the list is in use, so a
    // row never moves under the cursor (swarm-order-hold.ts).
    let treeRef: HTMLDivElement | undefined;
    const swarmOrder = useSwarmOrder({
        list: () => treeRef,
        zoom: zoomFactor,
        items: () => orderItems(keyedRows(), remote()),
    });
    const seats = useSwarmSeats(props.ctx, keyedRows, remoteByKey); // Group by lead (swarm-seats.tsx)
    // The filter keeps the rows it shows, in the order the list holds: it never re-settles the
    // order, and a change of the filter text is not held (the person asked for it).
    const filter = props.agents.filter;
    const shownOrder = createMemo(() => {
        const shown = filter.shown();
        const order = swarmOrder.order();
        return shown ? order.filter((key) => shown.has(key)) : order;
    });
    const listed = () => tree().length > 0 || remote().length > 0 || props.agents.stopped().length > 0;
    // Derive the currently-focused block ID from the active tab's layout model.
    // Switching a multi-tab pane to another tab keeps the SAME focused node and
    // only changes its active member, so focusedNode() (a memo returning the
    // node object) doesn't signal and a read of `.data.blockId` would stay on
    // the previous tab — the selection border stuck on one agent. Subscribing
    // to localTreeStateAtom (which every tab switch republishes) and reading
    // the active member the way the pane's own node model does
    // (layoutNodeModels.ts activeBlockId) keeps it current.
    const focusedBlockId = createMemo<string | null>(() => {
        const tabId = atoms.activeTabId();
        if (!tabId) return null;
        const layoutModel = getLayoutModelForTabById(tabId);
        if (!layoutModel) return null;
        return focusedActiveBlockId(layoutModel);
    });

    // The list cut into a labelled part per host and channel (swarm-origin-parts.ts). Labels show once
    // another instance has agents in the list; a part with nothing left to show after the filter is not there.
    const sections = createMemo(() => remoteSections(model.otherInstancesAtom()));
    const localLabel = createMemo(() => {
        const other = model.otherInstancesAtom();
        return localPartLabel(other?.hostname, other?.channel, sections().some((s) => s.tier === "host"));
    });
    const parts = createMemo(() =>
        partsByOrigin(shownOrder(), remoteByKey(), sections(), localLabel(), filter.stopped().length > 0)
    );
    const partIds = createMemo(() => parts().map((p) => p.id));
    const partsById = createMemo(() => new Map(parts().map((p) => [p.id, p] as const)));
    const labelled = () => remote().length > 0;

    return (
        // One list: this instance's agents and the other instances', working ones
        // first (swarm-order.ts; docs/specs/SPEC_SWARM_REFINEMENTS_2026_10_17.md §5).
        <>
            {/* Outside the list element: the order is held while the list is used, not while this is. */}
            <Show when={listed() || filter.text().trim() !== ""}>
                <SwarmFilterBar filter={filter} focusRef={props.filterFocusRef} />
            </Show>
            <Show when={filter.text().trim() !== "" && filter.counts().shown === 0}>
                <SwarmFilterEmpty filter={filter} />
            </Show>
            <Show when={tree().length > 0 || remote().length > 0}>
                <SwarmListHead model={model} agents={props.agents} seats={seats} />
            </Show>
            {/* The one scrolling list: a labelled part per host and channel (this machine's first), and the
                stopped agents at the end of this machine's part. */}
            <Show when={tree().length > 0 || remote().length > 0 || filter.stopped().length > 0}>
                <div
                    class="swarm-tree"
                    ref={(el) => {
                        treeRef = el;
                        swarmOrder.bindList(el);
                    }}
                    {...swarmOrder.listHandlers}
                >
                    {/* Keyed by id, so a reorder moves a part's rows instead of building them again. */}
                    <For each={partIds()}>
                        {(id) => (
                            <OriginPart
                                id={id}
                                part={partsById().get(id)}
                                labelled={labelled()}
                                seats={seats}
                                agents={props.agents}
                                focusedBlockId={focusedBlockId}
                                model={model}
                            />
                        )}
                    </For>
                </div>
            </Show>
            <NeedsNewerNotes data={model.otherInstancesAtom} />
        </>
    );
}
