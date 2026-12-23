// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which boards are factories, for the Factory pane, and which one it shows. A factory is a live board with a factory record;
// the window has no call that lists them, so each live board's ledger is asked (`factory: null` is a plain board).

import { createEffect, createMemo, createSignal, onCleanup, onMount, untrack, type Accessor } from "solid-js";

import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import type { KanbanBoardInfo } from "../kanban/kanban-types";

/** The boards that can be factories: archived ones (a factory creation undone archives its board) are left out. */
async function liveBoards(): Promise<KanbanBoardInfo[]> {
    const list = await RpcApi.KanbanListCommand(TabRpcClient, {});
    return (list.boards ?? []).filter((b) => !b.archived);
}

/** Those of `boards` that have a factory record. A board that cannot be asked is left out, never shown as a factory. */
async function factoriesAmong(boards: KanbanBoardInfo[]): Promise<KanbanBoardInfo[]> {
    const has = await Promise.all(
        boards.map((b) =>
            RpcApi.FactoryLedgerCommand(TabRpcClient, { board: b.slug }).then(
                (res) => res.factory != null,
                () => false
            )
        )
    );
    return boards.filter((_, i) => has[i]);
}

export interface Factories {
    /** The factories in board order, or null until the first read ends. */
    list: Accessor<KanbanBoardInfo[] | null>;
    /** The factory shown: the one asked for when it is one, else the first. Null with none, or before the first read. */
    slug: Accessor<string | null>;
    /** Ask for a factory (the picker, the pane's saved `factory:board`, a factory just made). */
    want: (slug: string) => void;
    wanted: Accessor<string | null>;
    /** A factory just made here counts as one before the list has it. */
    made: (slug: string) => void;
    /** Read the boards again and ask which are factories. */
    refresh: () => Promise<void>;
}

/**
 * The factories and the one shown. Read when the pane opens, when a board not among them is asked for, after a change made
 * here, and when the work queue moves and the set of boards is no longer the one last read.
 */
export function useFactories(saved: string | null): Factories {
    const [list, setList] = createSignal<KanbanBoardInfo[] | null>(null);
    const [wanted, setWanted] = createSignal<string | null>(saved);
    const [justMade, setJustMade] = createSignal<string | null>(null);
    let reads = 0;
    let boardsRead = "";

    const boardsKey = (boards: KanbanBoardInfo[]) => boards.map((b) => b.slug).join("\n");
    const read = async (boards: () => Promise<KanbanBoardInfo[] | null>): Promise<void> => {
        const mine = ++reads;
        try {
            const next = await boards();
            if (!next || mine !== reads) return;
            const found = await factoriesAmong(next);
            // A later read has started: its answer is the newer one.
            if (mine !== reads) return;
            boardsRead = boardsKey(next);
            setList(found);
            setJustMade(null);
        } catch {
            // Nothing to show is better than a plain board shown as a factory.
            if (mine === reads && list() === null) setList([]);
        }
    };
    const refresh = () => read(liveBoards);

    onMount(() => void refresh());
    onMount(() => {
        let looking = false;
        onCleanup(
            onMuxEvent(WpsEvent.WorkQueueChanged, () => {
                if (looking || list() === null) return;
                looking = true;
                void liveBoards()
                    .then((boards) => (boardsKey(boards) === boardsRead ? undefined : read(async () => boards)))
                    .catch(() => undefined)
                    .finally(() => (looking = false));
            })
        );
    });
    createEffect(() => {
        const slug = wanted();
        const known = untrack(list);
        if (slug && known && slug !== untrack(justMade) && !known.some((b) => b.slug === slug)) void refresh();
    });

    const slug = createMemo(() => {
        const found = list();
        const asked = wanted();
        if (asked && asked === justMade()) return asked;
        if (!found) return null;
        return found.some((b) => b.slug === asked) ? asked : (found[0]?.slug ?? null);
    });
    const made = (next: string) => {
        setJustMade(next);
        setWanted(next);
    };

    return { list, slug, want: (next) => void setWanted(next), wanted, made, refresh };
}
