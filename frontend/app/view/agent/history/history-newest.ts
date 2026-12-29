// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The current conversation shown up to a line (mode "jumped": Up from the conversation, a date picked, a tab moved) has
 * no cursor on the transcript. It still goes on being written: its count of lines is read again when something is, so
 * that Next and "Show newer" know of it, and once the person is at its end, with all of it loaded, it is followed again.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { createEffect, onCleanup, untrack } from "solid-js";
import type { HistoryReader } from "./history-reader-state";

/** A turn writes many records a second: they are counted at most this often. */
const RECOUNT_MS = 1_000;

export function useHistoryNewest(s: HistoryReader): void {
    let timer: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => clearTimeout(timer));

    const recount = async (): Promise<void> => {
        if (untrack(s.mode) !== "jumped") return;
        const seq = s.loadSeq;
        const resp = await RpcApi.BlockfileLineCountCommand(TabRpcClient, { block_id: s.readBlockId, filename: "output" }, { timeout: 5_000 }).catch(() => null);
        if (!resp || s.disposed || seq !== s.loadSeq || untrack(s.mode) !== "jumped") return;
        s.setTotalLines((had) => Math.max(had, resp.count));
    };
    s.act.recount = recount;
    s.act.noteWritten = () => {
        if (untrack(s.mode) !== "jumped") return;
        timer ??= setTimeout(() => {
            timer = undefined;
            // A hidden tab does no work: it counts when it is shown.
            if (!untrack(s.hidden)) void recount();
        }, RECOUNT_MS);
    };
    createEffect(() => {
        if (!s.hidden()) void untrack(recount);
    });

    createEffect(() => {
        if (s.mode() !== "jumped" || !s.followingSignal() || s.landing() || s.loading() || s.loadingOlder()) return;
        if (s.shownMode !== "jumped" || s.endLine() === 0 || s.endLine() < s.totalLines()) return;
        untrack(() => {
            s.setMode("live");
            void s.act.load(s.historyOffset());
        });
    });
}
