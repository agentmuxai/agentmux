// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Atlas pane: the Swarm's agents as a map (docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md). Agents are nodes in a
 * section per computer, or per lead (atlas-frames.tsx); a line runs from a lead to the agent that reports to it, and
 * from one computer to another only while an agent is pointed at or selected. The wheel zooms, a drag on the
 * background pans, and Refit lays the map out again to best fit the pane and shows all of it
 * (atlas-fitted-map.ts). A node opens a card; the card's Open and Start are the Swarm row's own actions.
 * A box dragged with Shift held (or with Select on) selects the agents it touches, for the Swarm's own Broadcast,
 * Stop and Supervisor mode (atlas-fleet-bar.tsx). A message between two agents draws a line from its sender to its
 * receiver as it happens, and a task one agent hands another a dotted one (atlas-flow-layer.tsx). A container agent
 * has its container as a frame round it, and the review bot and CI are nodes of their own (atlas-extras.tsx).
 */

import { leadName, specialtyTitle } from "@/app/agent-model/seat-format";
import { SeatSpecialty, SeatTag } from "@/app/agent-model/seat-tag";
import { tip } from "@/app/element/tip";
import { Button, CloseButton } from "@/app/element/ui";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { openAgentInActiveTab, startAgent } from "@/app/store/agent-runtime-live";
import { revealBlock } from "@/app/util/reveal-block";
import { createMemo, createRenderEffect, createSignal, For, Show, type Accessor, type JSX } from "solid-js";
import { ByKey } from "./atlas-by-key";
import { AtlasAgentIcon } from "./atlas-agent-icon";
import { AtlasTop } from "./atlas-bar";
import { CardFacts } from "./atlas-card-facts";
import { inContainer } from "./atlas-containers";
import { ExtraCard, ExtraNodes } from "./atlas-extras";
import { AtlasFleetBar } from "./atlas-fleet-bar";
import { flowEndResolver, labelKeepOut } from "./atlas-flow";
import { AtlasFlowLayer } from "./atlas-flow-layer";
import { useAtlasFold } from "./atlas-fold";
import { AtlasFrames, kindOf, StateMark, stateWord } from "./atlas-frames";
import type { AtlasAgent, AtlasRegion, AtlasState } from "./atlas-graph";
import { HostLabel, hostAttrs, machineDetail, onHost } from "./atlas-host-mark";
import { hostStyles, ringsDrawn, type HostStyle } from "./atlas-hosts";
import { compactNameSize, sameHeights, useAtlasFittedMap, useStandingGraph } from "./atlas-fitted-map";
import { nodeHeight, TASK_LINE_H, wholeCardsFit, NODE_H, NODE_W, type AtlasLayout, type NodeHeights } from "./atlas-layout";
import type { AtlasData } from "./atlas-model";
import { readAtlasLayout, type AtlasLayoutMode } from "./atlas-layout-mode";
import { useAtlasLasso } from "./atlas-lasso";
import { AtlasCrossLines, AtlasEdgeLines, reportLines, useAtlasFocus, type AtlasFocus } from "./atlas-lines";
import { elsewhereOf, NONE_ELSEWHERE, sameElsewhere, type Elsewhere, type LeadElsewhere } from "./atlas-links";
import { NOT_BACKGROUND, useAtlasPanZoom, type AtlasPanZoom } from "./atlas-pan-zoom";
import { selectionKeyOf } from "./atlas-select";
import { clampZoom, onWholePixels, type Viewport } from "./atlas-viewport";
import { nodeHeights, nodeTasksOf, showTaskLines, TASK_LINES_MIN_K } from "./atlas-node-tasks";
import { NodeTasksList, TaskCount } from "./atlas-node-tasks-view";
import { noteUnread, peerWorkOf, usePeerTasks, type PeerTasks } from "./atlas-peer-tasks";
import type { AtlasWork, NodeTasks } from "./atlas-work";
import { useAtlasTasks, useAtlasWork } from "./atlas-work-store";
import { t } from "@/app/i18n/i18n";
import { sayIfRefused } from "@/app/notification/action-failed";
import "./atlas.scss";
import "./atlas-frames.scss";

// Built when drawn, so a change of language shows.
const stateLabel = (state: AtlasState): string =>
    ({
        working: t("atlas.state.working"),
        waiting: t("atlas.state.waiting"),
        idle: t("atlas.state.idle"),
        error: t("atlas.state.error"),
        limited: t("atlas.state.limited"),
        signed_out: t("atlas.state.signedOut"),
        stopped: t("atlas.state.stopped"),
    })[state];

/** An agent's lead in another section, or one that isn't on the map: a button that goes to it, or its name alone. */
function LeadAway(props: { lead: LeadElsewhere; onGo: (key: string) => void }): JSX.Element {
    const words = () => `↑ ${props.lead.name}`;
    return (
        <Show when={props.lead.key} fallback={<span class="atlas-node__lead" {...tip(t("atlas.node.leadOff", { name: props.lead.name }))}>{words()}</span>}>
            {(key) => (
                <Button
                    variant="link"
                    class="atlas-node__lead"
                    aria-label={t("atlas.node.goToLead", { name: props.lead.name })}
                    {...tip(t("atlas.node.goToLead", { name: props.lead.name }))}
                    onClick={(e) => {
                        e.stopPropagation();
                        props.onGo(key());
                    }}
                >
                    {words()}
                </Button>
            )}
        </Show>
    );
}

/** "12k" for a context size. */
function tokensText(n: number): string {
    return n >= 1000 ? `${Math.round(n / 100) / 10}k`.replace(".0k", "k") : String(n);
}

interface NodeProps {
    agent: AtlasAgent;
    x: number;
    y: number;
    /** Its height: `NODE_H`, or taller with the lines of its tasks (atlas-layout.ts `nodeHeight`). */
    h: number;
    /** What it lists of its tasks, and whether the map is big enough to list them line by line. */
    tasks?: NodeTasks;
    lines: boolean;
    /** It says only its state and its name, in larger letters: the map is too small for the rest. */
    compact: boolean;
    /** Its host's ring and name; undefined for a machine this view does not know. */
    host: HostStyle | undefined;
    /** The host is on the card, in words and as a line at its foot: its section is a lead's, which can hold several. */
    hostShown: boolean;
    /** Its lead and its reports, where no line at rest shows them. */
    leadAway: LeadElsewhere | undefined;
    reportsAway: number;
    /** While an agent is in focus: this is it, is linked to it, or is neither. */
    link: "self" | "linked" | "quiet" | undefined;
    onPoint: (key: string | null) => void;
    onKeyboard: (key: string | null) => void;
    onGo: (key: string) => void;
    /** The map's scale: under the shared floor the model badge is left off (atlas-agent-icon.tsx MIN_BADGE_SCALE). */
    scale: number;
    selected: boolean;
    /** In the selection a fleet action reaches, or inside the box being dragged. */
    picked: boolean;
    onSelect: (key: string, e: MouseEvent | KeyboardEvent) => void;
}

/** A card's second line: the seat, what it is for, and at the end what no line or section says: tasks, its lead, its host. */
function NodeSeatLine(props: NodeProps): JSX.Element {
    const a = () => props.agent;
    /** With a lead or a computer to name beside it the seat says its role alone, and its tooltip the rest. */
    const alone = () => !!props.leadAway || props.hostShown;
    return (
        <span class="atlas-node__sub">
            <Show when={a().seat} fallback={<span class="atlas-node__muted">{t("seatFormat.noSeat")}</span>}>
                {(seat) => (
                    <>
                        <SeatTag
                            seat={alone() ? { ...seat(), qualifier: null } : seat()}
                            size="xs"
                            class="atlas-node__seat"
                            title={specialtyTitle(seat()) ?? (alone() ? (seat().qualifier ?? undefined) : undefined)}
                        />
                        <Show when={!alone()}>
                            <SeatSpecialty seat={seat()} class="atlas-node__specialty" />
                        </Show>
                    </>
                )}
            </Show>
            <span class="atlas-node__end">
                {/* Where the map is too small to list the tasks, how many there are. */}
                <Show when={props.lines ? undefined : props.tasks}>{(tasks) => <TaskCount total={tasks().total} />}</Show>
                <Show when={props.leadAway}>{(lead) => <LeadAway lead={lead()} onGo={props.onGo} />}</Show>
                <Show when={props.hostShown}>
                    <HostLabel style={props.host} />
                </Show>
            </span>
        </span>
    );
}

/** What the card says, for a screen reader. */
function nodeLabel(props: NodeProps): string {
    const a = props.agent;
    return [
        `${a.name}, ${stateLabel(a.state)}${onHost(props.host)}`,
        props.leadAway && t("atlas.node.reportsTo", { name: props.leadAway.name }),
        props.reportsAway > 0 && t("atlas.node.leadsElsewhere", { n: String(props.reportsAway) }),
        inContainer(a) && t("atlas.node.inContainer"),
        props.picked && t("atlas.node.selected"),
    ]
        .filter(Boolean)
        .join(", ");
}

function Node(props: NodeProps): JSX.Element {
    const a = () => props.agent;
    /** A compact card has no room for it. */
    const away = () => (props.compact ? 0 : props.reportsAway);
    return (
        <div
            role="button"
            tabindex="0"
            class={`atlas-node atlas-node--${kindOf(a().state)}`}
            classList={{
                "atlas-node--selected": props.selected,
                "atlas-node--picked": props.picked,
                "atlas-node--stale": a().stale,
                "atlas-node--container": inContainer(a()),
                "atlas-node--tasks": (props.lines && !!props.tasks) || away() > 0,
                "atlas-node--self": props.link === "self",
                "atlas-node--linked": props.link === "linked",
                "atlas-node--quiet": props.link === "quiet",
                "atlas-node--compact": props.compact,
            }}
            {...hostAttrs(props.host, props.hostShown)}
            data-key={a().key}
            data-container={a().container?.state}
            data-testid="atlas-node"
            style={{ left: `${props.x}px`, top: `${props.y}px`, width: `${NODE_W}px`, height: `${props.h}px` }}
            aria-pressed={props.selected}
            aria-label={nodeLabel(props)}
            {...tip(`${a().line ?? stateLabel(a().state)}${onHost(props.host)}`)}
            onClick={(e) => props.onSelect(a().key, e)}
            onPointerEnter={() => props.onPoint(a().key)}
            onPointerLeave={() => props.onPoint(null)}
            // A click focuses the card as well, and says nothing of the keyboard.
            onFocusIn={(e) => e.target.matches(":focus-visible") && props.onKeyboard(a().key)}
            onFocusOut={() => props.onKeyboard(null)}
            onKeyDown={(e) => {
                // A key on one of the task links is theirs.
                if (e.target !== e.currentTarget || (e.key !== "Enter" && e.key !== " ")) return;
                e.preventDefault();
                props.onSelect(a().key, e);
            }}
        >
            <span class="atlas-node__head">
                <span class="atlas-node__top">
                    <Show when={!props.compact}>
                        <AtlasAgentIcon agent={a()} scale={props.scale} />
                    </Show>
                    <StateMark kind={kindOf(a().state)} />
                    <span class="atlas-node__name">{a().name}</span>
                    <Show when={!props.compact && inContainer(a())}>
                        <i class="fa-solid fa-box atlas-node__kind" aria-hidden="true" />
                    </Show>
                    <Show when={!props.compact && stateWord(a().state)}>{(word) => <span class="atlas-node__state">{word()}</span>}</Show>
                    <Show when={props.picked}>
                        <i class="fa-solid fa-check atlas-node__check" aria-hidden="true" />
                    </Show>
                </span>
                <Show when={!props.compact}>
                    <NodeSeatLine {...props} />
                </Show>
            </span>
            <Show when={away() > 0}>
                <span class="atlas-node__away">{t("atlas.node.elsewhere", { n: String(away()) })}</span>
            </Show>
            <Show when={props.lines && props.tasks}>{(tasks) => <NodeTasksList tasks={tasks()} />}</Show>
        </div>
    );
}

/** The stopped agents, which the map does not draw: one chip that lists them with the host each is on, to Open or Start. */
function StoppedChip(props: { agents: { agent: AtlasAgent; host: string }[] }): JSX.Element {
    const [open, setOpen] = createSignal(false);
    return (
        <div class="atlas-fold" data-testid="atlas-stopped">
            <Button density="compact" aria-expanded={open()} onClick={() => setOpen(!open())}>
                {t("atlas.stopped", { n: props.agents.length })} {open() ? "▾" : "▴"}
            </Button>
            <Show when={open()}>
                <ul class="atlas-fold__list">
                    <For each={props.agents}>
                        {({ agent, host }) => (
                            <li>
                                <span class="atlas-fold__name">{agent.name}</span>
                                <span class="atlas-fold__host">{host}</span>
                                <Show when={agent.runtimeId}>
                                    <Button
                                        density="compact"
                                        onClick={() =>
                                            sayIfRefused(t("openFailed.named", { name: agent.name }), openAgentInActiveTab({ agent_id: agent.runtimeId!, name: agent.name }))
                                        }
                                    >
                                        {t("atlas.open")}
                                    </Button>
                                    <Button
                                        density="compact"
                                        onClick={() =>
                                            sayIfRefused(t("startFailed.named", { name: agent.name }), startAgent({ agent_id: agent.runtimeId!, name: agent.name }))
                                        }
                                    >
                                        {t("atlas.start")}
                                    </Button>
                                </Show>
                            </li>
                        )}
                    </For>
                </ul>
            </Show>
        </div>
    );
}

function Card(props: {
    agent: AtlasAgent;
    machineTitle: string;
    /** How the machine was found and what it says of itself (atlas-host-mark.tsx `machineDetail`). */
    machineDetail: string;
    agents: ReadonlyMap<string, AtlasAgent>;
    work: AtlasWork | null;
    onClose: () => void;
}): JSX.Element {
    const a = () => props.agent;
    return (
        <aside class="atlas-card" data-testid="atlas-card" aria-label={t("atlas.card.aria", { name: a().name })}>
            <header class="atlas-card__head">
                <StateMark kind={kindOf(a().state)} />
                <strong class="atlas-card__name">{a().name}</strong>
                <CloseButton size="sm" onClick={props.onClose} />
            </header>
            <dl class="atlas-card__rows">
                <dt>{t("atlas.card.state")}</dt>
                <dd>
                    {stateLabel(a().state)}
                    <Show when={a().stale}> {t("atlas.card.stale")}</Show>
                </dd>
                <Show when={a().line}>
                    <dt>{t("atlas.card.doing")}</dt>
                    <dd>{a().line}</dd>
                </Show>
                <Show when={a().currentTool}>
                    <dt>{t("atlas.card.tool")}</dt>
                    <dd>{a().currentTool}</dd>
                </Show>
                <dt>{t("atlas.card.seat")}</dt>
                <dd class="atlas-card__seat">
                    <Show when={a().seat} fallback={<span class="atlas-card__muted">{t("seatFormat.noSeat")}</span>}>
                        {(seat) => (
                            <>
                                <span class="atlas-card__seat-line">
                                    <SeatTag seat={seat()} size="xs" class="atlas-card__tag" title={specialtyTitle(seat())} />
                                    <SeatSpecialty seat={seat()} class="atlas-card__specialty" />
                                </span>
                                <span class="atlas-card__note">
                                    {t("seatFormat.reportsTo", { name: leadName(seat().lead) })}
                                </span>
                            </>
                        )}
                    </Show>
                </dd>
                <dt>{t("atlas.card.host")}</dt>
                <dd>
                    {props.machineTitle}
                    <Show when={props.machineDetail}>{(text) => <span class="atlas-card__detail"> · {text()}</span>}</Show>
                </dd>
                <Show when={a().provider}>
                    <dt>{t("atlas.card.provider")}</dt>
                    <dd>{a().provider}</dd>
                </Show>
                <CardFacts agent={a()} agents={props.agents} work={props.work} />
                <Show when={a().contextTokens}>
                    <dt>{t("atlas.card.context")}</dt>
                    <dd>{t("atlas.card.tokens", { size: tokensText(a().contextTokens!) })}</dd>
                </Show>
                <Show when={a().spend}>
                    <dt>{t("atlas.card.spend")}</dt>
                    <dd>
                        {t("atlas.card.ofCap", { pct: Math.round((a().spend!.spent / a().spend!.cap) * 100) })}
                    </dd>
                </Show>
            </dl>
            <Show when={!a().remote && (a().blockId || a().runtimeId)}>
                <div class="atlas-card__actions">
                    <Button
                        density="compact"
                        onClick={() => {
                            if (a().blockId) void revealBlock(a().blockId!, { source: "atlas" });
                            else sayIfRefused(t("openFailed.named", { name: a().name }), openAgentInActiveTab({ agent_id: a().runtimeId!, name: a().name }));
                        }}
                    >
                        {t("atlas.open")}
                    </Button>
                </div>
            </Show>
        </aside>
    );
}

const NO_NODE_HEIGHTS: NodeHeights = new Map();

/** On whole pixels of the screen, at rest as in a drag: between two the letters are blurred while the map is a layer. */
const panTransform = (v: Viewport, per: number): string => {
    const { x, y } = onWholePixels(v, per);
    return `translate(${x}px, ${y}px)`;
};

/** What lies under the cards: the sections and the lines of who reports to whom. */
function MapGround(props: Pick<AtlasMapProps, "data" | "layout" | "hosts" | "compact" | "elsewhere"> & { focus: AtlasFocus }): JSX.Element {
    const at = () => props.focus.key();
    const machines = createMemo(() => new Set([...props.focus.linked()].map((key) => props.data.agents().get(key)?.machine)));
    return (
        <>
            <AtlasFrames
                graph={props.data.graph()}
                layout={props.layout}
                hosts={props.hosts}
                compact={props.compact}
                quiet={(key) => at() !== null && !machines().has(key)}
            />
            <AtlasEdgeLines graph={props.data.graph()} elsewhere={props.elsewhere} layout={props.layout} focus={at()} />
            <Show when={at()}>{(key) => <AtlasCrossLines elsewhere={props.elsewhere} layout={props.layout} focus={key()} />}</Show>
        </>
    );
}

/** The messages and tasks on their way between agents. */
function MapFlows(props: Pick<AtlasMapProps, "data" | "layout" | "elsewhere">): JSX.Element {
    const shown = createMemo(() => props.data.graph().regions.flatMap((r) => r.shown));
    const flowEnd = createMemo(() => flowEndResolver(shown(), props.data.machines()));
    const framed = createMemo(() => new Set(shown().filter(inContainer).map((a) => a.key)));
    const keepOut = createMemo(() => labelKeepOut(props.layout));
    const rested = createMemo(() => reportLines(props.data.graph(), props.elsewhere, props.layout));
    return (
        <AtlasFlowLayer
            flows={props.data.flows()}
            resolve={flowEnd()}
            nodes={props.layout.nodes}
            framed={framed()}
            avoid={keepOut()}
            frameOut={props.layout.gaps.frame}
            edges={rested()}
            width={props.layout.width}
            height={props.layout.height}
        />
    );
}

interface AtlasMapProps {
    data: AtlasData;
    layout: AtlasLayout;
    /** Where the map is. While it is dragged it has a graphics layer of its own, so a step moves its picture and paints nothing. */
    zoom: Pick<AtlasPanZoom, "view" | "scale" | "pixels" | "panning" | "moving">;
    hosts: ReadonlyMap<string, HostStyle>;
    /** The sections are computers, not leads. */
    byMachine: boolean;
    elsewhere: Elsewhere;
    onGo: (key: string) => void;
    selected: string | null;
    picked: (agent: AtlasAgent) => boolean;
    /** What each node lists of its agent's tasks, and whether the map lists them line by line. */
    tasks: ReadonlyMap<string, NodeTasks>;
    lines: boolean;
    compact: boolean;
    /** Agents came or went: the cards move to their new places, and do not jump. */
    calm: boolean;
    onSelect: (key: string, e: MouseEvent | KeyboardEvent) => void;
}

/** The map itself: the sections, the lines and a node per running agent, in map pixels. */
function AtlasMap(props: AtlasMapProps): JSX.Element {
    const regions = () => props.data.graph().regions;
    const shownAgents = createMemo(() => regions().flatMap((r) => r.shown));
    const focus = useAtlasFocus(props.data.graph, () => props.selected, () => props.byMachine && !props.zoom.moving());
    return (
        // Where the map is, by itself: a drag writes this one style and works out nothing else, and the layer it is meanwhile
        // has no scale of its own, which would have the browser draw a small map from a larger picture (atlas.scss).
        <div
            class="atlas-pan"
            classList={{ "atlas-pan--calm": props.calm, "atlas-pan--panning": props.zoom.panning() }}
            ref={(el) => createRenderEffect(() => (el.style.transform = panTransform(props.zoom.view(), props.zoom.pixels())))}
            style={{
                width: `${props.layout.width * clampZoom(props.zoom.scale())}px`,
                height: `${props.layout.height * clampZoom(props.zoom.scale())}px`,
            }}
        >
            <div
                class="atlas-world"
                classList={{ "atlas-world--calm": props.calm }}
                style={{
                    "--atlas-name-size": `${compactNameSize(props.zoom.scale())}px`,
                    // A link is no thinner than a pixel on the screen, however small the map.
                    "--atlas-link-w": `${Math.max(1.5, 1.2 / clampZoom(props.zoom.scale()))}px`,
                    width: `${props.layout.width}px`,
                    height: `${props.layout.height}px`,
                    transform: `scale(${clampZoom(props.zoom.scale())})`,
                    // A container's frame closes in with the gaps it stands in (atlas.scss `.atlas-node--container`).
                    "--atlas-frame-out": `${props.layout.gaps.frame}px`,
                }}
            >
                <MapGround {...props} focus={focus} />
                <MapFlows data={props.data} layout={props.layout} elsewhere={props.elsewhere} />
                <ByKey each={shownAgents()}>
                    {(agent, key) => (
                        <Show when={props.layout.nodes.get(key)}>
                            {(p) => (
                                <Node
                                    agent={agent()}
                                    x={p().x}
                                    y={p().y}
                                    h={p().h ?? NODE_H}
                                    tasks={props.tasks.get(key)}
                                    lines={props.lines}
                                    compact={props.compact}
                                    host={props.hosts.get(agent().machine)}
                                    hostShown={!props.byMachine}
                                    leadAway={props.elsewhere.lead.get(key)}
                                    reportsAway={props.elsewhere.reports.get(key) ?? 0}
                                    link={focus.linkOf(key)}
                                    onPoint={focus.point}
                                    onKeyboard={focus.keyboard}
                                    onGo={(to) => {
                                        // The pointer still rests on the card it left from.
                                        focus.unpoint();
                                        props.onGo(to);
                                    }}
                                    scale={props.zoom.scale()}
                                    selected={props.selected === key}
                                    picked={props.picked(agent())}
                                    onSelect={props.onSelect}
                                />
                            )}
                        </Show>
                    )}
                </ByKey>
                <ExtraNodes
                    graph={props.data.graph()}
                    nodes={props.layout.nodes}
                    hosts={props.hosts}
                    hostShown={!props.byMachine}
                    selected={props.selected}
                    onSelect={props.onSelect}
                />
            </div>
        </div>
    );
}

/** The map's selection: which nodes are in the Swarm's selection, and the box and the clicks that put them there. */
function useAtlasSelection(data: AtlasData, zoom: AtlasPanZoom, layout: () => AtlasLayout) {
    const model = data.model;
    const [selecting, setSelecting] = createSignal(false);
    /** The Swarm's selection key of each node drawn that it can select, by the node's own key. */
    const keys = createMemo(() => {
        const map = new Map<string, string>();
        for (const region of data.graph().regions) {
            for (const agent of region.shown) {
                const key = selectionKeyOf(agent);
                if (key) map.set(agent.key, key);
            }
        }
        return map;
    });
    const nodeKeys = createMemo(() => [...keys().values()]);
    const lasso = useAtlasLasso({
        selecting,
        view: zoom.view,
        nodes: () => layout().nodes,
        onPick: (touched) => model.setManySelected(touched.flatMap((k) => keys().get(k) ?? []), true),
    });
    const picked = (agent: AtlasAgent) => {
        const key = keys().get(agent.key);
        return !!key && (model.selectedBlockIdsAtom().has(key) || lasso.touched().has(agent.key));
    };
    /** A click that selects rather than opens the card: with Select on, or with Shift, Ctrl or Cmd held. */
    const toggleFor = (agentKey: string, e: MouseEvent | KeyboardEvent): boolean => {
        const key = keys().get(agentKey);
        if (!key || !(selecting() || e.shiftKey || e.ctrlKey || e.metaKey)) return false;
        model.toggleSelected(key);
        return true;
    };
    return { selecting, setSelecting, nodeKeys, lasso, picked, toggleFor };
}

/** The box a drag draws to select agents, in the pane's own pixels. */
function LassoBox(props: { rect: { x: number; y: number; w: number; h: number } | null }): JSX.Element {
    return (
        <Show when={props.rect}>
            {(r) => (
                <div
                    class="atlas-lasso"
                    data-testid="atlas-lasso"
                    style={{ left: `${r().x}px`, top: `${r().y}px`, width: `${r().w}px`, height: `${r().h}px` }}
                />
            )}
        </Show>
    );
}

/** Each machine's host and its ring (drawn only when there is more than one host to tell apart, atlas-hosts.ts), and the stopped agents with their hosts. */
function useAtlasHosts(data: AtlasData) {
    const hosts = createMemo(() => hostStyles(data.graph().regions));
    const ring = createMemo(() => ringsDrawn(hosts()));
    /** The agents the map does not draw, each with the host it is on. */
    const stopped = createMemo(() =>
        data.graph().regions.flatMap((r) => r.folded.map((agent) => ({ agent, host: hosts().get(r.key)?.name ?? "" })))
    );
    return { hosts, ring, stopped };
}

/** The room the card of a selected agent takes at the pane's right (atlas.scss `.atlas-card`). */
const CARD_ROOM = 290;

/** The height at the pane's bottom the fitted map leaves to a line of notes, and to each further one (atlas.scss `.atlas-notes`). */
const NOTES_H = 26;
const NOTE_LINE_H = 16;

/** What the map leaves out or could not read, in its bottom left corner: the cloud, a machine's own trouble, the stopped agents. */
function AtlasNotes(props: {
    data: AtlasData;
    hosts: ReadonlyMap<string, HostStyle>;
    stopped: { agent: AtlasAgent; host: string }[];
    stoppedCount: number;
    /** The computers whose trouble nothing else on the map says. */
    troubled: readonly AtlasRegion[];
}): JSX.Element {
    return (
        <div class="atlas-notes">
            <Show when={props.data.cloudUnavailable()}>
                <div data-testid="atlas-cloud-note">{t("atlas.cloudNote")}</div>
            </Show>
            <For each={props.troubled}>
                {(r) => (
                    <div data-testid="atlas-machine-note">
                        {props.hosts.get(r.key)?.name ?? r.title}: {machineDetail(r)}
                    </div>
                )}
            </For>
            <Show when={props.stoppedCount > 0}>
                <StoppedChip agents={props.stopped} />
            </Show>
        </div>
    );
}

/** The agent a node key names, if there is one (a key can also name a folded or extra node). */
function agentOf(data: AtlasData, key: string | null): AtlasAgent | undefined {
    return key ? data.agents().get(key) : undefined;
}

/** What the other computers say of their agents' tasks, and the map's data with a note on each one that can't say. */
function usePeers(given: AtlasData, ctx: PaneTabHostContext): { data: AtlasData; peers: Accessor<PeerTasks> } {
    // They are asked only while the map is on screen and shows an agent of one.
    const looking = createMemo(() => ctx.visibility() === "active" && given.graph().regions.some((r) => r.shown.some((a) => a.remote)));
    const { tasks, unread } = usePeerTasks(looking);
    return { data: { ...given, graph: createMemo(() => noteUnread(given.graph(), unread())) }, peers: tasks };
}

/** Each shown agent's tasks for its node, and the node heights they make when listed line by line. */
function useNodeTasks(data: AtlasData, peers: Accessor<PeerTasks>, elsewhere: Accessor<Elsewhere>) {
    const tasks = useAtlasTasks();
    const shown = createMemo(() => data.graph().regions.flatMap((r) => r.shown));
    const nodeTaskLists = createMemo(() => nodeTasksOf(shown(), tasks(), peers()));
    const listed = createMemo(() => nodeHeights(nodeTaskLists()));
    const lineHeights = createMemo(() => withAwayLine(listed(), elsewhere()), undefined, { equals: sameHeights });
    /** The heights with no task listed. */
    const plainHeights = createMemo(() => withAwayLine(NO_NODE_HEIGHTS, elsewhere()), undefined, { equals: sameHeights });
    return { tasks, nodeTaskLists, listed, lineHeights, plainHeights };
}

/** Who reports to whom in another section. Of the agents as they are now, for the name of a lead that is not on the map; not under a hand that moves it. */
function useElsewhere(data: AtlasData, byMachine: () => boolean, moving: () => boolean): Accessor<Elsewhere> {
    return createMemo<Elsewhere>(
        (standing) => (!byMachine() ? NONE_ELSEWHERE : standing !== NONE_ELSEWHERE && moving() ? standing : elsewhereOf(data.graph())),
        NONE_ELSEWHERE,
        { equals: sameElsewhere }
    );
}

/** `heights` with one more line for each lead that has reports in other sections: "↓ 5 elsewhere". */
function withAwayLine(heights: NodeHeights, elsewhere: Elsewhere): NodeHeights {
    if (elsewhere.reports.size === 0) return heights;
    const out = new Map(heights);
    for (const key of elsewhere.reports.keys()) out.set(key, heights.has(key) ? heights.get(key)! + TASK_LINE_H : nodeHeight(1));
    return out;
}

/** How a machine was found and what it says of itself, for the card of an agent on it. */
function machineDetailOf(data: AtlasData, machine: string): string {
    const m = data.graph().regions.find((r) => r.key === machine);
    return m ? machineDetail(m) : "";
}

/** A press on the background pans or draws the selection box; a release ends either. */
function useAtlasBackground(sel: ReturnType<typeof useAtlasSelection>, zoom: AtlasPanZoom, onBackground: () => void) {
    const onPointerDown = (e: PointerEvent & { currentTarget: HTMLDivElement }) => {
        if (!sel.lasso.wants(e) || (e.target as HTMLElement).closest(NOT_BACKGROUND)) return zoom.onPointerDown(e);
        onBackground();
        sel.lasso.start(e, e.currentTarget);
    };
    const onPointerUp = (e: PointerEvent) => {
        sel.lasso.onPointerUp(e);
        zoom.onPointerUp(e);
    };
    return { onPointerDown, onPointerUp };
}

/** What the notes at the map's bottom say, and the room the map leaves them. */
function useAtlasNoted(data: AtlasData, byMachine: () => boolean, legend: () => boolean) {
    const stoppedCount = createMemo(() => data.graph().regions.reduce((n, r) => n + r.folded.length, 0));
    // A computer's trouble is on its section's strip, or By seat in the legend. One with nothing drawn has no section.
    const said = (r: AtlasRegion) => (byMachine() ? r.shown.length + r.orphans.length > 0 : legend());
    const troubled = createMemo(() => data.graph().regions.filter((r) => (r.note || r.stale) && !said(r)));
    const room = createMemo(() => {
        const lines = Number(stoppedCount() > 0) + Number(data.cloudUnavailable()) + troubled().length;
        return lines === 0 ? 0 : NOTES_H + (lines - 1) * NOTE_LINE_H;
    });
    return { stoppedCount, troubled, room };
}

/** The card of what is selected on the map: an agent's, or a container's or a service's. */
function SelectedCard(props: {
    data: AtlasData;
    hosts: ReadonlyMap<string, HostStyle>;
    selected: string | null;
    tasks: Parameters<typeof useAtlasWork>[1];
    peers: PeerTasks;
    onClose: () => void;
}): JSX.Element {
    const { data } = props;
    const selectedAgent = () => agentOf(data, props.selected);
    // Branch is this instance's fact: an agent of another instance has no pane here to ask about, only what its computer
    // says of its tasks.
    const theirs = createMemo(() => {
        const agent = selectedAgent();
        return agent?.remote ? peerWorkOf(agent, props.peers) : null;
    });
    const work = useAtlasWork(() => {
        const agent = selectedAgent();
        return agent && !agent.remote ? agent : null;
    }, props.tasks);
    return (
        <Show when={selectedAgent()} fallback={<ExtraCard graph={data.graph()} selected={props.selected} onClose={props.onClose} />}>
            {(agent) => (
                <Card
                    agent={agent()}
                    machineTitle={props.hosts.get(agent().machine)?.name ?? data.machines().get(agent().machine)?.title ?? ""}
                    machineDetail={machineDetailOf(data, agent().machine)}
                    agents={data.agents()}
                    work={agent().remote ? theirs() : work()}
                    onClose={props.onClose}
                />
            )}
        </Show>
    );
}

export function AtlasView(props: { data: AtlasData; ctx: PaneTabHostContext }): JSX.Element {
    const { ctx } = props;
    const { data, peers } = usePeers(props.data, ctx);
    const mode = createMemo<AtlasLayoutMode>(() => readAtlasLayout(ctx.meta()));
    const [selected, setSelected] = createSignal<string | null>(null);
    const { hosts, ring, stopped } = useAtlasHosts(data);
    const byMachine = () => mode() === "machine";
    const { stoppedCount, troubled, room } = useAtlasNoted(data, byMachine, ring);
    // The pane is measured before the first draw and the layout is formed for its shape, so the first paint is
    // already fitted (the view reads the layout lazily: it is made right below).
    let pane: HTMLDivElement | undefined;
    const fold = useAtlasFold(() => pane, () => data.swarm.filter.text() !== "");
    const rows = () => `${fold.folded()}${fold.search()}${fold.keys()}`;
    const zoom = useAtlasPanZoom(() => layout(), mode, () => setSelected(null), room, rows);
    const graph = useStandingGraph(data.graph, () => zoom.moving() || sel.lasso.rect() !== null);
    // Zoomed in past the fitted view, the gaps close up (`zoom.spread`), so more of the cards are in the pane.
    const elsewhere = useElsewhere(data, byMachine, zoom.moving);
    const { tasks, nodeTaskLists, listed, lineHeights, plainHeights } = useNodeTasks(data, peers, elsewhere);
    // Nodes list their tasks line by line when the fitted map with the lines is big enough to read them, or the person has
    // zoomed in to a scale that is. Otherwise a node says how many it has, and keeps the height every node has.
    const linesFit = createMemo(
        () => listed().size > 0 && wholeCardsFit(graph(), mode(), zoom.shape(), lineHeights(), TASK_LINES_MIN_K)
    );
    const lines = createMemo(() => listed().size > 0 && showTaskLines(linesFit(), zoom.closer(), zoom.scale()));
    const heights = createMemo(() => (lines() ? lineHeights() : plainHeights()));
    const { layout, compact, calm, refit } = useAtlasFittedMap({ graph, mode, heights, zoom });
    const sel = useAtlasSelection(data, zoom, layout);
    const shownCount = createMemo(() => data.graph().regions.reduce((n, r) => n + r.shown.length + r.orphans.length, 0));
    const { onPointerDown, onPointerUp } = useAtlasBackground(sel, zoom, () => setSelected(null));
    const goTo = (key: string) => {
        setSelected(key);
        zoom.reveal(key, CARD_ROOM);
        pane?.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`)?.focus({ preventScroll: true });
    };
    const onEscape = () => (sel.lasso.rect() ? sel.lasso.cancel() : setSelected(null));
    return (
        <div class="atlas" data-testid="atlas" ref={pane} onKeyDown={(e) => e.key === "Escape" && onEscape()}>
            <AtlasTop
                data={data}
                ctx={ctx}
                fold={fold}
                mode={mode()}
                zoom={zoom}
                selecting={sel.selecting()}
                onSelecting={sel.setSelecting}
                onRefit={refit}
                ring={ring() && !byMachine()}
                hosts={hosts()}
            />
            <div
                class="atlas-viewport"
                classList={{ "atlas-viewport--selecting": sel.selecting() }}
                ref={zoom.setViewport}
                data-testid="atlas-viewport"
                onWheel={zoom.onWheel}
                onPointerDown={onPointerDown}
                onPointerMove={(e) => {
                    sel.lasso.onPointerMove(e);
                    zoom.onPointerMove(e);
                }}
                onPointerUp={onPointerUp}
                onPointerCancel={onPointerUp}
            >
                <Show when={shownCount() > 0 || stoppedCount() > 0} fallback={<div class="atlas-empty">{t("atlas.empty")}</div>}>
                    <AtlasMap
                        data={data}
                        layout={layout()}
                        zoom={zoom}
                        hosts={hosts()}
                        byMachine={byMachine()}
                        elsewhere={elsewhere()}
                        onGo={goTo}
                        selected={selected()}
                        picked={sel.picked}
                        tasks={nodeTaskLists()}
                        lines={lines() && !compact()}
                        compact={compact()}
                        calm={calm() && !zoom.moving()}
                        onSelect={(key, e) => sel.toggleFor(key, e) || setSelected(key)}
                    />
                </Show>
                <LassoBox rect={sel.lasso.rect()} />
                <AtlasNotes
                    data={data}
                    hosts={hosts()}
                    stopped={stopped()}
                    stoppedCount={stoppedCount()}
                    troubled={troubled()}
                />
                <SelectedCard data={data} hosts={hosts()} selected={selected()} tasks={tasks} peers={peers()} onClose={() => setSelected(null)} />
            </div>
            {/* Under the map, not over it: the map's top left stays put when the first agent is selected and this appears. */}
            <AtlasFleetBar model={data.model} swarm={data.swarm} selecting={sel.selecting()} nodeKeys={sel.nodeKeys} />
        </div>
    );
}
