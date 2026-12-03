// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a click on another computer's agent in the Swarm does
 * (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §6): if this computer is
 * paired with the agent's host, a remote pane opens in the current tab, watching; if not, the row asks for the
 * pairing code the host shows, and opens the pane once this computer has paired.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { openRemotePane } from "@/app/view/agent/open-remote-pane";
import type { RemoteComputerInfo } from "@/types/rpc/RemoteComputerInfo";
import type { RemoteRow } from "./swarm-remote";

/** What the click goes through, so a test can stand in for srv and the layout. */
export interface RemoteOpenDeps {
    computers(): Promise<RemoteComputerInfo[]>;
    pair(link: string): Promise<RemoteComputerInfo>;
    open(computer: string, agent: string, opts: { agentName: string; provider?: string }): Promise<unknown>;
}

export const realOpenDeps: RemoteOpenDeps = {
    computers: async () => (await RpcApi.RemotePaneComputersCommand(TabRpcClient)).computers,
    pair: (link) => RpcApi.RemotePanePairCommand(TabRpcClient, { link }, { timeout: 30_000 }),
    open: (computer, agent, opts) => openRemotePane({ computer, agent }, opts),
};

/** A row that can be opened: an agent of a computer on the LAN that was seen lately. */
export function isOpenable(row: RemoteRow): boolean {
    return row.section.tier === "lan" && !row.section.stale && !!row.section.host;
}

/** The computer this one paired with whose name is `host` (names compare without case). */
export function pairedComputerFor(host: string, computers: readonly RemoteComputerInfo[]): RemoteComputerInfo | undefined {
    const want = host.trim().toLowerCase();
    return computers.find((c) => c.hostname.trim().toLowerCase() === want);
}

export type RemoteOpenOutcome = { kind: "opened" } | { kind: "unpaired" };

function openFor(row: RemoteRow, computer: RemoteComputerInfo, deps: RemoteOpenDeps): Promise<unknown> {
    return deps.open(computer.id, row.agent.name, { agentName: row.agent.name, provider: row.agent.provider });
}

/** A click or Enter on the row: opens the pane when paired, else says the row needs pairing first. */
export async function openRemoteRow(row: RemoteRow, deps: RemoteOpenDeps = realOpenDeps): Promise<RemoteOpenOutcome> {
    const computer = pairedComputerFor(row.section.host, await deps.computers());
    if (!computer) return { kind: "unpaired" };
    await openFor(row, computer, deps);
    return { kind: "opened" };
}

/** The pairing code (or link) the host showed, entered at the row: pairs with that host, then opens the pane. */
export async function pairAndOpenRemoteRow(row: RemoteRow, link: string, deps: RemoteOpenDeps = realOpenDeps): Promise<void> {
    const computer = await deps.pair(link.trim());
    await openFor(row, computer, deps);
}
