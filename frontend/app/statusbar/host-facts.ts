// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The host facts the status bar panels show (`host.facts`: what this computer announces on the LAN, when this version was
 * installed, who shares the data folder). Read from srv, so they are there on the Headless page too; an srv that does not
 * have the call, or does not answer, leaves them null and the panels show what else they know.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { HostPanelFacts } from "@/types/rpc/HostPanelFacts";
import { createEffect, createSignal, type Accessor } from "solid-js";

/** The facts now, and again whenever what `refreshOn` reads changes (the LAN switch, the daemon's verdict). */
export function useHostFacts(refreshOn?: () => unknown): Accessor<HostPanelFacts | null> {
    const [facts, setFacts] = createSignal<HostPanelFacts | null>(null);
    createEffect(() => {
        refreshOn?.();
        let asked: Promise<HostPanelFacts>;
        try {
            asked = RpcApi.HostFactsCommand(TabRpcClient);
        } catch {
            return;
        }
        void asked.then(setFacts, () => {});
    });
    return facts;
}
