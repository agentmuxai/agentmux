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
import { createNewPaneBlock } from "@/app/store/block-layout-actions";
import { getProvider } from "./providers";
import { retiredProviderFormat } from "./providers/retired-providers";

/** The meta that says how to read a remote agent's transcript: its provider and that provider's output format. */
export function remoteProviderMeta(provider: string | undefined): Record<string, string> {
    if (!provider) return {};
    const format = getProvider(provider)?.styledOutputFormat ?? retiredProviderFormat(provider);
    return { agentProvider: provider, ...(format ? { agentOutputFormat: format } : {}) };
}

/** The block a remote pane opens with: its view, the agent it shows, and how to read its transcript. */
export function remotePaneBlockDef(target: RemoteTarget, opts: { agentName?: string; provider?: string; computerName?: string } = {}): BlockDef {
    const { provider, computerName } = opts;
    return {
        meta: {
            view: "agent",
            agentId: remoteAgentId(target),
            [REMOTE_COMPUTER_KEY]: target.computer,
            [REMOTE_AGENT_KEY]: target.agent,
            agentName: opts.agentName ?? target.agent,
            // For the pane's heading, should the pairing be gone before the pane first asks; the pairing's own name replaces it.
            ...(computerName ? { "remote:computer_name": computerName } : {}),
            ...remoteProviderMeta(provider),
        },
    } as BlockDef;
}

/** Opens the pane in the current tab; the new block's id. */
export function openRemotePane(target: RemoteTarget, opts: { agentName?: string; provider?: string; computerName?: string } = {}): Promise<string> {
    return createNewPaneBlock(remotePaneBlockDef(target, opts));
}
