// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Opens a pane over an agent on another computer, in the current tab (the Swarm's remote row;
 * docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §6, "From the Swarm").
 *
 * The pane is an ordinary agent pane whose block says whose agent it shows (`remote:computer`, `remote:agent`) and
 * carries an agent id of its own that no agent here has (remote-pane-guard.ts). It opens watching: nothing in its
 * meta turns driving on, and the pane makes no call that could.
 */

import { REMOTE_AGENT_KEY, REMOTE_COMPUTER_KEY, remoteAgentId, type RemoteTarget } from "@/app/store/remote-pane-guard";
import { createBlock } from "@/app/store/block-layout-actions";
import { getProvider } from "./providers";
import { retiredProviderFormat } from "./providers/retired-providers";

/** The block a remote pane opens with: its view, the agent it shows, and how to read its transcript. */
export function remotePaneBlockDef(target: RemoteTarget, opts: { agentName?: string; provider?: string } = {}): BlockDef {
    const { provider } = opts;
    const format = provider ? (getProvider(provider)?.styledOutputFormat ?? retiredProviderFormat(provider)) : undefined;
    return {
        meta: {
            view: "agent",
            agentId: remoteAgentId(target),
            [REMOTE_COMPUTER_KEY]: target.computer,
            [REMOTE_AGENT_KEY]: target.agent,
            agentName: opts.agentName ?? target.agent,
            ...(provider ? { agentProvider: provider } : {}),
            ...(format ? { agentOutputFormat: format } : {}),
        },
    } as BlockDef;
}

/** Opens the pane in the current tab; the new block's id. */
export function openRemotePane(target: RemoteTarget, opts: { agentName?: string; provider?: string } = {}): Promise<string> {
    return createBlock(remotePaneBlockDef(target, opts));
}
