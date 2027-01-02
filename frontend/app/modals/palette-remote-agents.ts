// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/*
 * The palette's agents on the person's other computers: the rows the Fleet pane lists, and what a click there
 * does. Read after the palette has painted, each time it is shown, so opening it waits for nothing.
 */

import { t } from "@/app/i18n/i18n";
import { pushNotification } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { isOpenable, remoteRows, remoteSections, type RemoteRow, type SwarmOtherInstances } from "@/app/view/swarm/swarm-remote";
import { afterPaint } from "@/perf/instant-path";
import { createEffect, createSignal, on, onMount } from "solid-js";

/** Agents that choosing can act on: of a computer seen lately that is paired with this one, or is the person's own. */
export function offeredRows(data: SwarmOtherInstances | null | undefined): RemoteRow[] {
    const byName = new Map<string, RemoteRow>();
    for (const row of remoteRows(remoteSections(data))) {
        if (!isOpenable(row) || !(row.section.pairedComputer || row.section.myComputer)) continue;
        byName.set(`${row.section.key}/${row.agent.name}`, row);
    }
    return [...byName.values()];
}

const [rows, setRows] = createSignal<RemoteRow[]>([]);
let rowsKey = "[]";

async function load(): Promise<void> {
    try {
        const next = offeredRows(await RpcApi.SwarmOtherInstancesCommand(TabRpcClient, {}));
        // Only what a row shows or does: last-seen times move with every answer and would rebuild the list.
        const key = JSON.stringify(
            next.map(({ section: s, agent: a }) => [s.key, s.title, s.pairedComputer, s.myComputer, a.name, a.provider, a.status, a.seat])
        );
        if (key === rowsKey) return;
        rowsKey = key;
        setRows(next);
    } catch {
        // No answer is not "no agents": the last rows stay.
    }
}

/** The other computers' agents: the last ones read. Call inside a component, with whether the palette is shown. */
export function useRemoteAgentRows(live: () => boolean): () => RemoteRow[] {
    const refresh = () => afterPaint(() => void load());
    onMount(refresh);
    // The palette is built once and kept hidden: every showing reads again.
    createEffect(on(live, (shown) => shown && refresh(), { defer: true }));
    return rows;
}

function say(name: string, message: string): void {
    pushNotification({
        icon: "fa-triangle-exclamation",
        title: t("openFailed.named", { name }),
        message,
        timestamp: new Date().toISOString(),
        type: "error",
        expiration: Date.now() + 15_000,
    });
}

/** Selecting one: what a click on its Fleet row does, saying what stands in the way when that opens nothing. */
export async function goToRemoteAgent(row: RemoteRow): Promise<void> {
    const { name } = row.agent;
    const host = row.section.host;
    try {
        // Loaded here: the pane opener reads the object store, which the palette's importers must not.
        const { openRemoteRow, standingWords } = await import("@/app/view/swarm/swarm-remote-open");
        const outcome = await openRemoteRow(row);
        if (outcome.kind === "opened") return;
        say(name, outcome.kind === "unpaired" ? t("palette.remote.pairInFleet", { host, agent: name }) : standingWords(outcome, host));
    } catch (err) {
        say(name, t("swarm.remote.failed", { message: err instanceof Error ? err.message : String(err) }));
    }
}
