// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Shared pieces of the hex and Large text find-strip state: the srv bytes search,
 * the open/text/status/busy signals and the single-search-at-a-time guard.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { createEffect, createSignal, on, onCleanup, type Accessor } from "solid-js";
import type { SearchCall } from "./hex/hex-find";

export const searchBytesOnSrv: SearchCall = (req) => RpcApi.FileSearchBytesCommand(TabRpcClient, req);

/**
 * The file was rewritten or cut short: a search in flight (or, with no `whileBusy`,
 * any match on show) is stale, so reset it.
 */
export function whenFileChanges(revision: Accessor<number> | undefined, endSearch: () => void, whileBusy?: Accessor<boolean>) {
    if (!revision) return;
    createEffect(on(revision, () => (!whileBusy || whileBusy()) && endSearch(), { defer: true }));
}

export function createFindStrip(focusGrid: () => void) {
    const [open, setOpen] = createSignal(false);
    const [text, setText] = createSignal("");
    const [status, setStatus] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    let input: HTMLInputElement | undefined;
    let run = 0;
    const stop = () => {
        run++;
        setBusy(false);
    };
    const beginRun = () => {
        const mine = ++run;
        setBusy(true);
        setStatus("Searching…");
        return mine;
    };
    const isCurrent = (mine: number) => mine === run;
    const endRun = (mine: number) => {
        if (isCurrent(mine)) setBusy(false);
    };
    const openStrip = () => {
        setOpen(true);
        queueMicrotask(() => {
            input?.focus();
            input?.select();
        });
    };
    const closeStrip = (before: () => void) => {
        before();
        setOpen(false);
        focusGrid();
    };
    onCleanup(stop);
    return {
        open,
        text,
        status,
        busy,
        setText,
        setStatus,
        stop,
        beginRun,
        isCurrent,
        endRun,
        openStrip,
        closeStrip,
        bindInput: (el: HTMLInputElement) => (input = el),
    };
}
