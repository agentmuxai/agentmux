// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a click on another computer's agent in the Swarm does
 * (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §6): if this computer is
 * paired with the agent's host, a remote pane opens in the current tab, watching; if the host is my own computer that
 * this one holds no pairing to watch, it is asked to offer it again, and the row says what stands in the way when that
 * brings none (not ticked there, blocked there, or no connection); otherwise, and for one of mine whose AgentMux is
 * from before lists, it asks for the pairing link the host shows, and opens the pane once this computer has paired.
 * A pairing the row still names but this computer no longer keeps counts as none.
 *
 * Which paired computer a host is comes from srv (`paired_computer` on the host: its address and name), never from
 * the host's name alone, which two machines may share.
 */

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { openRemotePane } from "@/app/view/agent/open-remote-pane";
import type { RemoteComputerInfo } from "@/types/rpc/RemoteComputerInfo";
import type { RemotePaneAskResult } from "@/types/rpc/RemotePaneAskResult";
import { isOpenable, type RemoteRow } from "./swarm-remote";

/** What the click goes through, so a test can stand in for srv and the layout. */
export interface RemoteOpenDeps {
    pair(link: string): Promise<RemoteComputerInfo>;
    /** Whether this computer still keeps the pairing `computer`. */
    kept(computer: string): Promise<boolean>;
    /** Asks my own computer `installId` to offer its agents again. */
    ask(installId: string): Promise<RemotePaneAskResult>;
    open(computer: string, agent: string, opts: { agentName: string; provider?: string; computerName?: string }): Promise<unknown>;
}

export const realOpenDeps: RemoteOpenDeps = {
    pair: (link) => RpcApi.RemotePanePairCommand(TabRpcClient, { link }, { timeout: 30_000 }),
    kept: async (computer) => (await RpcApi.RemotePaneComputersCommand(TabRpcClient, { timeout: 10_000 })).computers.some((c) => c.id === computer),
    ask: (installId) => RpcApi.RemotePaneAskCommand(TabRpcClient, { install_id: installId }, { timeout: 45_000 }),
    open: (computer, agent, opts) => openRemotePane({ computer, agent }, opts),
};

export { isOpenable };

/** What stands in the way of an outcome, in words; empty when nothing does, and for `unpaired`. */
export function standingWords(outcome: RemoteOpenOutcome | undefined, host: string): string {
    if (outcome?.kind === "not_ticked") return t("swarm.remote.tickThere", { host });
    if (outcome?.kind === "blocked") return t("swarm.remote.blocked", { host });
    if (outcome?.kind !== "unreached") return "";
    const cant = t("connectivity.cantReach", { list: host });
    return outcome.port ? `${cant} ${t("lanPairing.allowPort", { port: String(outcome.port) })}` : cant;
}

export type RemoteOpenOutcome =
    | { kind: "opened" }
    | { kind: "unpaired" }
    | { kind: "not_ticked" }
    | { kind: "blocked" }
    | { kind: "unreached"; port: number };

/** Opens the pane for the row's agent on the paired computer `computer`. */
export function openRemoteComputer(row: RemoteRow, computer: string, deps: RemoteOpenDeps = realOpenDeps): Promise<unknown> {
    return deps.open(computer, row.agent.name, { agentName: row.agent.name, provider: row.agent.provider, computerName: row.section.host });
}

/** A click or Enter on the row: opens the pane when it can be watched, else says what stands in the way. */
export async function openRemoteRow(row: RemoteRow, deps: RemoteOpenDeps = realOpenDeps): Promise<RemoteOpenOutcome> {
    // The row may be a refresh old: srv says whether the pairing it names is still kept.
    let computer = row.section.pairedComputer;
    if (computer && !(await deps.kept(computer))) computer = undefined;
    if (!computer) {
        if (!row.section.myComputer) return { kind: "unpaired" };
        const asked = await deps.ask(row.section.myComputer);
        // From before lists: it is watched by a link, as it was.
        if (asked.outcome === "too_old") return { kind: "unpaired" };
        if (asked.outcome === "blocked") return { kind: "blocked" };
        if (asked.outcome === "unreached") return { kind: "unreached", port: asked.port };
        if (asked.outcome !== "connected") return { kind: "not_ticked" };
        computer = asked.computer;
    }
    await openRemoteComputer(row, computer, deps);
    return { kind: "opened" };
}

/** The pairing link the host showed, pasted at the row: pairs with that host; the computer it is now. */
export function pairRemoteRow(link: string, deps: RemoteOpenDeps = realOpenDeps): Promise<RemoteComputerInfo> {
    return deps.pair(link.trim());
}
