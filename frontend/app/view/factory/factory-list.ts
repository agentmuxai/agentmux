// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which boards are factories, for the Factory pane, and which one it shows. A factory is a live board with a factory record;
// the window has no call that lists them, so each live board's ledger is asked (`factory: null` is a plain board).

import { createEffect, createMemo, createSignal, untrack, type Accessor } from "solid-js";

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import type { KanbanBoardInfo } from "../kanban/kanban-types";

/** The boards that can be factories: archived ones (a factory creation undone archives its board) are left out. */
async function liveBoards(): Promise<KanbanBoardInfo[]> {
    const list = await RpcApi.KanbanListCommand(TabRpcClient, { boards_only: true });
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
 * The factories and the one shown. Read when the pane opens, each time it comes back in front, when a board not among them is
 * asked for, and after a change made here; never while the pane is not in front. This reads nothing on the work queue's events (the
 * board list is large and the queue moves all the time); the pane asks for a throttled re-read on them while its cards show.
 */
export function useFactories(saved: string | null, visible: () => boolean): Factories {
    const [list, setList] = createSignal<KanbanBoardInfo[] | null>(null);
    const [wanted, setWanted] = createSignal<string | null>(saved);
    const [justMade, setJustMade] = createSignal<string | null>(null);
    const front = createMemo(visible);
    let reads = 0;

    const refresh = async (): Promise<void> => {
        if (!untrack(front)) return;
        const mine = ++reads;
        try {
            const found = await factoriesAmong(await liveBoards());
            // A later read has started: its answer is the newer one.
            if (mine !== reads) return;
            setList(found);
            setJustMade(null);
        } catch {
            // Nothing to show is better than a plain board shown as a factory.
            if (mine === reads && list() === null) setList([]);
        }
    };

    createEffect(() => {
        if (front()) void refresh();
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
