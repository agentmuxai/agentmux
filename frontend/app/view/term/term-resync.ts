// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { backendStatusAtom } from "@/app/store/backendStatus";
import { resyncsOnConnChange } from "@/app/store/conn-status-rules";
import { onReconnectRefresh } from "@/app/store/domain-store";
import type { ConnStatus } from "@/types/rpc/ConnStatus";
import { createEffect, createMemo, onCleanup } from "solid-js";

interface ResyncTerm {
    hasResized: boolean;
    resyncController: (reason: string, opts?: { norespawn: boolean }) => unknown;
}

/** In a terminal's component: asks srv for the terminal's process again whenever it may be gone. Without it the pane looks
 *  alive and takes keys that reach nothing. */
export function followTermResync(connStatus: () => ConnStatus, term: () => ResyncTerm | null | undefined): void {
    const status = createMemo(connStatus);
    let lastConnStatus = status();
    let lastBackendStatus = backendStatusAtom();

    createEffect(() => {
        const cs = status();
        const resync = term()?.hasResized && resyncsOnConnChange(lastConnStatus, cs);
        lastConnStatus = cs;
        if (resync) term()?.resyncController("resync handler");
    });

    // The desktop app says when its server is back after a crash or a restart. A local terminal's connection status never
    // changes then.
    createEffect(() => {
        const bs = backendStatusAtom();
        if (bs === "running" && lastBackendStatus !== "running") term()?.resyncController("backend-restart");
        lastBackendStatus = bs;
    });

    // A page in a browser is told nothing: it only gets its connection back, to the same server or to one that started
    // meanwhile and has no process for this pane. The same server may hold a shell the person ended, which stays ended.
    onCleanup(
        onReconnectRefresh(() => {
            if (term()?.hasResized) term()?.resyncController("page reconnected", { norespawn: true });
        })
    );
}
