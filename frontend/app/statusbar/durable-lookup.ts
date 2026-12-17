// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the window knows about the targets of a row's durable action (notification/durable-action.ts): a pane is there while
 * its block is in the window's object cache (read without starting a fetch), an agent while it is on the roster. Where the cache has lost a closed pane the
 * button is hidden; where it still holds one that is gone, the reveal says so (`tellRevealFailure`) and nothing is moved.
 */
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import * as MOS from "@/store/mos";
import type { TargetLookup } from "@/app/notification/durable-action";

export const liveTargets: TargetLookup = {
    paneExists: (blockId) => MOS.peekMuxObject<MuxObj>(MOS.makeORef("block", blockId)) != null,
    agentExists: (agentId) => sharedAgentRuntime().rows().some((r) => r.agent_id === agentId),
};
