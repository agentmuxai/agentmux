// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The tasks of the agents on the person's other computers (docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md §6.3). srv asks
 * each computer (`GET /api/v1/peer-tasks`, crates/srv/src/server/remote_ops/peer_tasks.rs) and answers at once with what is
 * current; here it is asked while the map is on screen, and what it said is dropped when the map no longer is. The agents of
 * a computer that is off, too old or refuses list nothing, and the computer's own note on the map says why (`noteUnread`).
 */

import { batch, createEffect, createSignal, onCleanup, type Accessor } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { COLUMNS, prLabel, type ColumnId } from "../kanban/kanban-columns";
import type { AtlasAgent, AtlasGraph } from "./atlas-graph";
import { srvJson } from "./atlas-srv";
import type { AtlasTask, AtlasWork } from "./atlas-work";

/** How often the map asks srv again. */
export const PEER_REFRESH_MS = 15_000;
/** How soon it asks again while a computer's answer is still on its way. */
export const PEER_SOON_MS = 1_000;

/** One agent's tasks, as its computer listed them: the first few, and how many there are. */
export interface PeerAgentTasks {
    tasks: AtlasTask[];
    total: number;
}

/** By the machine's key on the map (`AtlasMachine.key`), then the agent's name in lower case. */
export type PeerTasks = ReadonlyMap<string, ReadonlyMap<string, PeerAgentTasks>>;

const NONE: PeerTasks = new Map();

/** Why a computer of the person's own has no tasks to show, by srv's word for it. */
const UNREAD = {
    no_answer: "atlas.unread.noAnswer",
    outdated: "atlas.unread.outdated",
    refused: "atlas.unread.refused",
    clock: "atlas.unread.clock",
    not_asked: "atlas.unread.notAsked",
} as const;

/** The computers whose tasks can't be shown, by the machine's key on the map, and why. */
export type PeerUnread = ReadonlyMap<string, keyof typeof UNREAD>;

const ALL_READ: PeerUnread = new Map();

/** srv's answer. */
interface PeerTasksAnswer {
    machines?: Record<string, { agent: string; total: number; tasks: { num: number; title: string; column: string; held: boolean; pr_url?: string }[] }[]>;
    unread?: Record<string, string>;
    /** A computer's answer is still on its way. */
    asking?: boolean;
}

const columnFrom = (id: string): ColumnId => COLUMNS.find((c) => c.id === id)?.id ?? "backlog";

export function readPeerTasks(answer: PeerTasksAnswer | null): PeerTasks {
    const machines = Object.entries(answer?.machines ?? {});
    if (machines.length === 0) return NONE;
    return new Map(
        machines.map(([machine, agents]) => [
            machine,
            new Map(
                agents.map((a) => [
                    a.agent.toLowerCase(),
                    {
                        total: a.total,
                        tasks: a.tasks.map((task) => ({
                            num: task.num,
                            title: task.title,
                            pr: task.pr_url ? { url: task.pr_url, label: prLabel(task.pr_url) } : null,
                            column: columnFrom(task.column),
                            held: task.held,
                            elsewhere: true,
                        })),
                    },
                ])
            ),
        ])
    );
}

export function readUnread(answer: PeerTasksAnswer | null): PeerUnread {
    const known = Object.entries(answer?.unread ?? {}).filter((e): e is [string, keyof typeof UNREAD] => Object.hasOwn(UNREAD, e[1]));
    return known.length > 0 ? new Map(known) : ALL_READ;
}

/** The map with, in the note of each computer that shows agents and whose tasks can't be shown, why. */
export function noteUnread(graph: AtlasGraph, unread: PeerUnread): AtlasGraph {
    const why = (key: string) => unread.get(key);
    if (!graph.regions.some((r) => r.shown.length > 0 && why(r.key))) return graph;
    const regions = graph.regions.map((r) => {
        const said = r.shown.length > 0 ? why(r.key) : undefined;
        return said ? { ...r, note: [r.note, t(UNREAD[said])].filter(Boolean).join(" · ") } : r;
    });
    return { ...graph, regions };
}

/** What the computer of `agent` says of its tasks, or null: nothing, or a computer that has not been seen lately. */
export function peerTasksOf(agent: AtlasAgent, peers: PeerTasks): PeerAgentTasks | null {
    if (agent.stale) return null;
    const theirs = peers.get(agent.machine)?.get(agent.name.toLowerCase());
    return theirs && theirs.total > 0 ? theirs : null;
}

/** The same, for the agent's card. Its clone and branch are its computer's own. */
export function peerWorkOf(agent: AtlasAgent, peers: PeerTasks): AtlasWork | null {
    const theirs = peerTasksOf(agent, peers);
    return theirs ? { repo: null, branch: null, tasks: theirs.tasks, more: Math.max(0, theirs.total - theirs.tasks.length) } : null;
}

/** The other computers' tasks while `looking`: asked every `PEER_REFRESH_MS`, and sooner while one has still to answer. */
export function usePeerTasks(looking: Accessor<boolean>): { tasks: Accessor<PeerTasks>; unread: Accessor<PeerUnread> } {
    const [tasks, setTasks] = createSignal<PeerTasks>(NONE);
    const [unread, setUnread] = createSignal<PeerUnread>(ALL_READ);
    const show = (answer: PeerTasksAnswer | null) =>
        batch(() => {
            setTasks(readPeerTasks(answer));
            setUnread(readUnread(answer));
        });
    createEffect(() => {
        if (!looking()) return show(null);
        let timer: ReturnType<typeof setTimeout> | undefined;
        let stopped = false;
        let last = "";
        const ask = async () => {
            const answer = await srvJson<PeerTasksAnswer>("/api/v1/peer-tasks");
            if (stopped) return;
            // The same answer again draws nothing again.
            const now = JSON.stringify([answer?.machines ?? {}, answer?.unread ?? {}]);
            if (now !== last) show(answer);
            last = now;
            timer = setTimeout(() => void ask(), answer?.asking ? PEER_SOON_MS : PEER_REFRESH_MS);
        };
        void ask();
        onCleanup(() => {
            stopped = true;
            clearTimeout(timer);
        });
    });
    return { tasks, unread };
}
