// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a click on another computer's agent in the Swarm does
 * (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §6): if this computer is
 * paired with the agent's host, a remote pane opens in the current tab, watching; if the host is my own computer that
 * has not ticked Watch, the row says where to tick it there; otherwise it asks for the pairing link the host shows, and
 * opens the pane once this computer has paired.
 *
 * Which paired computer a host is comes from srv (`paired_computer` on the host: its address and name), never from
 * the host's name alone, which two machines may share.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { openRemotePane } from "@/app/view/agent/open-remote-pane";
import type { RemoteComputerInfo } from "@/types/rpc/RemoteComputerInfo";
import type { RemoteRow } from "./swarm-remote";

/** What the click goes through, so a test can stand in for srv and the layout. */
export interface RemoteOpenDeps {
    pair(link: string): Promise<RemoteComputerInfo>;
    open(computer: string, agent: string, opts: { agentName: string; provider?: string }): Promise<unknown>;
}

export const realOpenDeps: RemoteOpenDeps = {
    pair: (link) => RpcApi.RemotePanePairCommand(TabRpcClient, { link }, { timeout: 30_000 }),
    open: (computer, agent, opts) => openRemotePane({ computer, agent }, opts),
};

/** A row that can be opened: an agent of a computer on the LAN that was seen lately. */
export function isOpenable(row: RemoteRow): boolean {
    return row.section.tier === "lan" && !row.section.stale;
}

type RemoteOpenOutcome = { kind: "opened" } | { kind: "unpaired" } | { kind: "not_ticked" };

/** Opens the pane for the row's agent on the paired computer `computer`. */
export function openRemoteComputer(row: RemoteRow, computer: string, deps: RemoteOpenDeps = realOpenDeps): Promise<unknown> {
    return deps.open(computer, row.agent.name, { agentName: row.agent.name, provider: row.agent.provider });
}

/** A click or Enter on the row: opens the pane when it can be watched, else says what stands in the way. */
export async function openRemoteRow(row: RemoteRow, deps: RemoteOpenDeps = realOpenDeps): Promise<RemoteOpenOutcome> {
    const computer = row.section.pairedComputer;
    if (!computer) return { kind: row.section.myComputer ? "not_ticked" : "unpaired" };
    await openRemoteComputer(row, computer, deps);
    return { kind: "opened" };
}

/** The pairing link the host showed, pasted at the row: pairs with that host; the computer it is now. */
export function pairRemoteRow(link: string, deps: RemoteOpenDeps = realOpenDeps): Promise<RemoteComputerInfo> {
    return deps.pair(link.trim());
}
