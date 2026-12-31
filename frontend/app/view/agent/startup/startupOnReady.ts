// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the pane does once the agent is connected: on a first connect (no existing session) the
 * startup sequence is sent as the opening turn (sendStartupSequence.ts). Built before the launch
 * flow that calls it; `send` is read only when it runs, so it can come from a hook created later.
 * A stopped agent's opening turn is held and goes out when somebody starts it.
 */

import { createEffect } from "solid-js";
import { getApi } from "@/app/store/global";
import { snapshot as paneSnapshot } from "@/app/store/agent-pane-state-store";
import { workingFromPhase } from "@/app/store/agent-pane-state/types";
import { RpcApi, type AgentDefinition } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { loadAccounts } from "@/app/view/identity/identity-model";
import type { LogFn } from "../../../agent-model/types";
import { DESIRED_META_KEY } from "../unavailable/agent-unavailable";
import { sendStartupSequence } from "./sendStartupSequence";

export function startupOnReady(opts: {
    blockId: string;
    agentId: string;
    block: () => { meta?: Record<string, unknown> } | null | undefined;
    currentAgent: () => AgentDefinition | undefined;
    peerAgents: () => AgentDefinition[];
    providerDisplayName: () => string;
    send: (payload: string) => Promise<void>;
    log: LogFn;
}): () => Promise<void> {
    const stopped = () => opts.block()?.meta?.[DESIRED_META_KEY] === "stopped";
    const isBusy = () => workingFromPhase(paneSnapshot(opts.blockId)?.turnPhase ?? { kind: "Idle" });
    let held = false;
    const run = () =>
        sendStartupSequence({
            holdWhileStopped: () => {
                held = stopped();
                return held;
            },
            sessionId: () => opts.block()?.meta?.["agent:sessionid"] as string | undefined,
            agent: opts.currentAgent,
            providerDisplayName: opts.providerDisplayName,
            workDir: () => (opts.block()?.meta?.["cmd:cwd"] as string | undefined) ?? "",
            version: () => getApi().getAboutModalDetails().version,
            peerAgents: opts.peerAgents,
            peerLabels: () => RpcApi.AgentPeerLabelsCommand(TabRpcClient),
            getAgentContent: (contentType) => RpcApi.GetAgentContentCommand(TabRpcClient, { agent_id: opts.agentId, content_type: contentType }),
            listIdentities: () => RpcApi.ListAgentIdentitiesCommand(TabRpcClient, { agent_id: opts.agentId }),
            loadAccounts,
            send: opts.send,
            isBusy,
            log: opts.log,
        });
    // Start doesn't run the launch flow again, so the held turn goes out here. One already under way (a message
    // woke the agent) is left alone.
    createEffect(() => {
        if (stopped() || !held) return;
        held = false;
        if (!isBusy()) void run();
    });
    return run;
}
