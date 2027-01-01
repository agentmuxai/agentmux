// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Atlas's data source: the Swarm's own agents (docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md §5.5), as `AtlasAgent`
 * rows on `AtlasMachine`s. No second data path: it reads what `useSwarmAgents` and the seat info read, so the map and
 * the list always agree, and the filter is the Swarm's. What is not an agent comes from where it lives: this
 * machine's containers from the container status store, the review bot and CI from the pull request lines.
 */

import { readSeatMeta } from "@/app/agent-model/seat-format";
import { unavailableOfMeta } from "@/app/store/agent-unavailable";
import { sharedContainerStatus } from "@/app/store/container-status-live";
import { lanInstancesAtom, MOS } from "@/app/store/global";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { knownSrvPlatform, UI_VERSION } from "@/app/store/srv-info";
import { awaitsBrowserAnswer, isAwaitingUser } from "@/app/store/swarm-line";
import { shallowEqual } from "@/app/util/by-key";
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import type { LanInstance } from "@/types/rpc/LanInstance";
import { parseRuntimeKind, runtimeKindOfBlockMeta } from "@/util/runtime-kind";
import { createMemo, type Accessor } from "solid-js";
import { createPacedMemo } from "../agent/typing-pace";
import { containerRuntimeNote, containersByAgent, orphanContainers } from "./atlas-containers";
import type { AtlasFlow } from "./atlas-flow";
import { useAtlasFlows } from "./atlas-flow-store";
import {
    buildAtlasGraph,
    type AtlasAgent,
    type AtlasContainer,
    type AtlasGraph,
    type AtlasMachine,
    type AtlasState,
} from "./atlas-graph";
import { useSwarmAgents, type SwarmAgents } from "../swarm/swarm-agent-list";
import { phaseToDisplayStatus } from "../swarm/swarm-display-status";
import { remoteAgentKey } from "../swarm/swarm-fleet-targets";
import type { AgentTreeNode, SwarmViewModel } from "../swarm/swarm-model";
import { platformLabel, remoteSections, shownVersion, type RemoteAgentState, type RemoteRow } from "../swarm/swarm-remote";
import { useSwarmSeats } from "../swarm/swarm-seats";
import { chipStatus } from "../swarm/swarm-status-chip";
import { t } from "@/app/i18n/i18n";

/** The key of the machine this window's AgentMux runs on. */
const LOCAL_MACHINE = "local";

const REMOTE_STATES: Record<RemoteAgentState, AtlasState> = {
    working: "working",
    waiting: "waiting",
    idle: "idle",
    stopped: "stopped",
    error: "error",
    limited: "limited",
    signed_out: "signed_out",
};

/** A remote agent's state; one its instance did not report, or this build does not know, reads as idle. */
function remoteAtlasState(status: string | null | undefined): AtlasState {
    return status && Object.hasOwn(REMOTE_STATES, status) ? REMOTE_STATES[status as RemoteAgentState] : "idle";
}

const RUNTIME_STATES: Record<AgentRuntime["state"], AtlasState> = {
    stopped: "stopped",
    starting: "stopped",
    idle: "idle",
    working: "working",
    waiting_on_user: "waiting",
    limited: "limited",
    signed_out: "signed_out",
    error: "error",
};

function runtimeAtlasState(state: AgentRuntime["state"]): AtlasState {
    return RUNTIME_STATES[state] ?? "stopped";
}

type Meta = Record<string, unknown> | undefined;

function spendOf(meta: Meta): AtlasAgent["spend"] {
    const s = meta?.["agent:spend_today"] as { spent?: unknown; cap?: unknown } | undefined;
    return typeof s?.spent === "number" && typeof s.cap === "number" && s.cap > 0 ? { spent: s.spent, cap: s.cap } : null;
}

/** The name messages reach an agent by, as its launch put it in its pane's environment. */
function routeOf(meta: Meta): string | null {
    const id = (meta?.["cmd:env"] as Record<string, unknown> | undefined)?.["AGENTMUX_AGENT_ID"];
    return typeof id === "string" && id.trim() ? id.trim() : null;
}

/** One of this instance's agents, from its Swarm row and its pane's meta, with the container it runs in. */
function localAgent(
    key: string,
    node: AgentTreeNode,
    info: { agentId: string | null; seat: AtlasAgent["seat"] },
    containers: ReadonlyMap<string, AtlasContainer>
): AtlasAgent {
    const meta: Meta = node.blockId ? MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", node.blockId))()?.meta : undefined;
    const display = node.blockId
        ? phaseToDisplayStatus(node.blockId, node.agentStatus)
        : node.agentStatus === "running"
          ? "working"
          : "idle";
    const chip = chipStatus(display, isAwaitingUser(meta, node.agentStatus), awaitsBrowserAnswer(meta, node.agentStatus));
    const live = chip !== "idle";
    const unavailable = unavailableOfMeta(meta, live, Date.now());
    const state: AtlasState =
        display === "error"
            ? "error"
            : chip === "question"
              ? "waiting"
              : chip === "working"
                ? "working"
                : (unavailable?.reason ?? "idle");
    const runtimeId = typeof meta?.["agentId"] === "string" ? (meta["agentId"] as string) : null;
    return {
        key,
        name: node.agentName,
        provider: node.agentProvider,
        state,
        line: node.line.text || null,
        machine: LOCAL_MACHINE,
        agentId: info.agentId,
        route: routeOf(meta),
        seat: info.seat,
        contextTokens: node.contextTokens,
        currentTool: node.currentTool,
        blockId: node.blockId,
        runtimeId,
        remote: false,
        stale: false,
        spend: spendOf(meta),
        runtime: node.blockId ? runtimeKindOfBlockMeta(meta) : null,
        container: (runtimeId && containers.get(runtimeId)) || null,
    };
}

/** A created agent that has no row: stopped, or running with no pane. */
function runtimeAgent(row: AgentRuntime): AtlasAgent {
    return {
        key: `runtime:${row.agent_id}`,
        name: row.name,
        provider: row.provider || null,
        state: runtimeAtlasState(row.state),
        line: null,
        machine: LOCAL_MACHINE,
        agentId: row.agent_id,
        seat: null,
        contextTokens: null,
        currentTool: null,
        blockId: row.block_id ?? null,
        runtimeId: row.agent_id,
        remote: false,
        stale: false,
        runtime: parseRuntimeKind(row.runtime) ?? null,
    };
}

function remoteAgent(row: RemoteRow, key: string, agentId: string | null, seat: AtlasAgent["seat"]): AtlasAgent {
    const { agent, section } = row;
    return {
        key,
        name: agent.name,
        provider: agent.provider ?? null,
        state: remoteAtlasState(agent.status),
        line: agent.line?.trim() || null,
        machine: section.key,
        agentId,
        seat,
        contextTokens: null,
        currentTool: null,
        blockId: null,
        runtimeId: null,
        remote: true,
        stale: section.stale,
        account: agent.account ? { id: agent.account, label: agent.account_label?.trim() || null } : null,
        // As its instance reports it; an older build says nothing, and nothing is shown.
        runtime: parseRuntimeKind(agent.runtime) ?? null,
    };
}

const OS_OF: Record<string, string> = { win32: "windows", darwin: "macos", linux: "linux" };

const versionKey = (host: string, channel: string) => `${host.toLowerCase()}/${channel}`;

/** The AgentMux version each computer on the LAN says it runs, by its name and channel; none where two share both and differ. */
function lanVersions(peers: readonly LanInstance[]): Record<string, string | undefined> {
    const out: Record<string, string | undefined> = {};
    for (const p of peers) {
        const [key, version] = [versionKey(p.hostname, p.channel), shownVersion(p.version)];
        out[key] = key in out && out[key] !== version ? undefined : version;
    }
    return out;
}

export interface AtlasData {
    graph: Accessor<AtlasGraph>;
    /** The Swarm's model: its selection and fleet actions are the map's too. */
    model: SwarmViewModel;
    /** The Swarm's list, for its filter bar. */
    swarm: SwarmAgents;
    /** Every agent, by key, for the card. */
    agents: Accessor<Map<string, AtlasAgent>>;
    machines: Accessor<Map<string, AtlasMachine>>;
    /** The messages and task hand-overs on show now, as srv reports them. */
    flows: Accessor<readonly AtlasFlow[]>;
    /** srv's last read of the account's other machines failed: the cloud tier shown may be old, or missing. */
    cloudUnavailable: Accessor<boolean>;
}

/** The Swarm's agents as Atlas's graph, following the Swarm's own stores and its filter. */
export function useAtlasData(model: SwarmViewModel, ctx: PaneTabHostContext): AtlasData {
    const swarm = useSwarmAgents(model, ctx);
    const seats = useSwarmSeats(ctx, swarm.keyedRows, swarm.remoteByKey);

    // By itself, and the same for as long as no version changes: a computer on the LAN is heard from every few seconds.
    const versions = createMemo(() => lanVersions(lanInstancesAtom()), undefined, { equals: shallowEqual });
    const machines = createMemo<AtlasMachine[]>(() => {
        const other = model.otherInstancesAtom();
        const local: AtlasMachine = {
            key: LOCAL_MACHINE,
            title: other?.hostname || t("statusBar.hostPanel.thisComputer"),
            badge: t("atlasModel.thisMachine"),
            platform: platformLabel(OS_OF[knownSrvPlatform() ?? ""]),
            version: UI_VERSION,
            stale: false,
            seenAtMs: null,
            unnamed: !other?.hostname,
        };
        const sections = remoteSections(other).map<AtlasMachine>((s) => ({
            key: s.key,
            title: s.title,
            badge: s.badge,
            cloud: s.tier === "cloud",
            platform: s.platform,
            version: s.tier === "lan" ? versions()[versionKey(s.host, s.key.slice(s.key.lastIndexOf("/") + 1))] : undefined,
            stale: s.stale,
            seenAtMs: s.seenAtMs,
        }));
        return [local, ...sections];
    });

    const containerStatus = sharedContainerStatus();
    const agentContainers = createMemo(() => containersByAgent(containerStatus.containers()));

    /** The agents on the map; `shown` is the Swarm filter's keys, or null for every agent. */
    const collectAgents = (shown: ReadonlySet<string> | null): AtlasAgent[] => {
        const info = seats.info();
        const containers = agentContainers();
        const out: AtlasAgent[] = [];
        for (const [key, node] of swarm.keyedRows()) {
            if (shown && !shown.has(key)) continue;
            const i = info.get(key);
            out.push(localAgent(key, node, { agentId: i?.agentId ?? null, seat: i?.seat ?? null }, containers));
        }
        // With a filter on, the Swarm's own list of the stopped agents that match; with none, all of them.
        for (const row of shown ? swarm.filter.stopped() : swarm.stopped()) out.push(runtimeAgent(row));
        for (const row of swarm.remote()) {
            const key = remoteAgentKey(row.section, row.agent);
            if (shown && !shown.has(key)) continue;
            const i = info.get(key);
            out.push(remoteAgent(row, key, i?.agentId ?? null, i?.seat ?? readSeatMeta({ "agent:seat": row.agent.seat })));
        }
        return out;
    };
    // The agents and their graph, made again outside the event that changed them and after a pause in typing
    // (agent/typing-pace.ts): a change to any one agent makes the whole graph, and its layout follows. The filter's
    // words and the pane coming into view are the person's own, and are applied at once.
    const drawn = createPacedMemo(
        () => {
            const list = collectAgents(swarm.filter.shown());
            // This machine, with what is wrong with its container runtime, if anything.
            const note = containerRuntimeNote(containerStatus.runtime(), list, containerStatus.containers());
            const noted = note ? machines().map((m) => (m.key === LOCAL_MACHINE ? { ...m, note } : m)) : machines();
            // A container no agent uses matches no filter: with one on, the map is the agents that match.
            const orphans = swarm.filter.shown() ? [] : orphanContainers(containerStatus.containers(), LOCAL_MACHINE);
            return { list, graph: buildAtlasGraph(noted, list, { orphans }) };
        },
        () => {
            swarm.filter.query();
            ctx.visibility();
        }
    );

    const live = useAtlasFlows();

    const graph = () => drawn().graph;
    const agents = createMemo(() => new Map(drawn().list.map((a) => [a.key, a] as const)));
    const machineMap = createMemo(() => new Map(machines().map((m) => [m.key, m] as const)));
    const cloudUnavailable = () => model.otherInstancesAtom()?.cloud === "unavailable";
    return { graph, model, swarm, agents, machines: machineMap, flows: live.flows, cloudUnavailable };
}
