// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the status bar's Factory item shows (docs/specs/SPEC_FACTORY_STATUS_BAR_PILL_2026_12_30.md): the factories, and
// which of their tasks wait, stopped or are being worked. The tasks are the ones the Work tab reads (factory-work-data.ts),
// sorted the same way, so the two never disagree.

import { createEffect, createSignal, on, onCleanup, type Accessor } from "solid-js";

import { attentionLevel, onAttention } from "@/app/attention/attention";
import { openDestination } from "@/app/deeplinks/open";
import { setBlockMeta } from "@/app/store/block-meta";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { sectionKeyOf } from "@/app/store/pane-sections";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import type { KanbanBoardInfo } from "../kanban/kanban-types";
import { WORK_REREAD_MS, type WorkItem } from "./factory-work-data";

/** The states the item says, the most pressing first. */
export const FACTORY_STATES = ["waiting", "stopped", "working"] as const;
export type FactoryState = (typeof FACTORY_STATES)[number];

/** How long a failure is shown after the task stopped. */
export const STOPPED_FOR_MS = 24 * 60 * 60 * 1000;

/** How often the item reads while the window is seen: an agent that starts to wait, or is answered, moves no queue. */
export const STATUS_POLL_MS = 30_000;

/** Whether someone may be looking at this window. Nothing is read for one nobody can see. */
export function useWindowSeen(): Accessor<boolean> {
    const [seen, setSeen] = createSignal(attentionLevel() !== "away");
    onCleanup(onAttention((level) => setSeen(level !== "away")));
    return seen;
}

/** A task's state for the item, or null when it has none to say. A cancelled task is not a failure. */
export function factoryStateOf(item: WorkItem, now: number): FactoryState | null {
    if (item.result === "needs_attention") return "waiting";
    if (item.task.state === "failed") return item.endedAt === null || now - item.endedAt < STOPPED_FOR_MS ? "stopped" : null;
    return item.result === "running" ? "working" : null;
}

export interface FactoryLine {
    item: WorkItem;
    state: FactoryState;
}

export interface FactoryLines {
    board: KanbanBoardInfo;
    /** Waiting first, then stopped, then working. */
    lines: FactoryLine[];
}

export function factoryLines(boards: readonly KanbanBoardInfo[], items: readonly WorkItem[], now: number): FactoryLines[] {
    return boards.map((board) => {
        const own = items
            .filter((item) => item.board.slug === board.slug)
            .flatMap((item) => {
                const state = factoryStateOf(item, now);
                return state ? [{ item, state }] : [];
            });
        return { board, lines: FACTORY_STATES.flatMap((state) => own.filter((line) => line.state === state)) };
    });
}

const sameBoards = (a: KanbanBoardInfo[], b: KanbanBoardInfo[]) =>
    a.length === b.length && a.every((board, i) => board.slug === b[i].slug && board.name === b[i].name);

/** The live boards that are factories. Read at the start and after the work queue moves, at most once a wait; what was
 *  missed while the window was not seen is read when it is. */
export function useFactoryBoards(seen: Accessor<boolean>): Accessor<KanbanBoardInfo[]> {
    const [boards, setBoards] = createSignal<KanbanBoardInfo[]>([], { equals: sameBoards });
    let reads = 0;
    let waiting: ReturnType<typeof setTimeout> | undefined;
    const read = async (): Promise<void> => {
        const mine = ++reads;
        try {
            const list = await RpcApi.KanbanListCommand(TabRpcClient, { boards_only: true });
            if (mine === reads) setBoards((list.boards ?? []).filter((b) => b.factory && !b.archived));
        } catch {
            // What was last read stays.
        }
    };
    void read();
    let missed = false;
    const readIfSeen = () => {
        missed = !seen();
        if (!missed) void read();
    };
    createEffect(on(seen, (now) => now && missed && readIfSeen(), { defer: true }));
    onCleanup(
        onMuxEvent(WpsEvent.WorkQueueChanged, () => {
            waiting ??= setTimeout(() => {
                waiting = undefined;
                readIfSeen();
            }, WORK_REREAD_MS);
        })
    );
    onCleanup(() => clearTimeout(waiting));
    return boards;
}

/** Open the Factory pane on its Work tab, showing one factory. The pane reads `factory:workOf` and clears it. */
export async function openFactoryWork(slug: string): Promise<void> {
    const landed = await openDestination("agentmux://factory", { source: { kind: "person", via: "click" } });
    if (landed.blockId) await setBlockMeta(landed.blockId, { [sectionKeyOf("factory")]: "work", "factory:workOf": slug });
}
