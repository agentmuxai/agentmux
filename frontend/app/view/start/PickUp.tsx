// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The empty tab's short list of agents to go back to. It shows only what is already known: no spinner, and no
 *  heading with nothing under it. */

import { createEffect, createMemo, createSignal, Index, type JSX, Show } from "solid-js";

import { Button } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { openDestination } from "@/app/deeplinks/open";
import { goToAgent } from "@/app/modals/palette-agents";
import { attentionItems } from "@/app/notification/attention-list";
import { waitingText } from "@/app/notification/waiting-for-you";
import { sharedAgentRuntime } from "@/app/store/agent-runtime-live";
import { atoms, MOS } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { readLivePhrase, readPaneSummary } from "@/app/store/swarm-line";
import type { HistoryAgent } from "@/types/rpc/HistoryAgent";
import { formatTimeAgo } from "@/util/format-time";

import { knownAgents } from "./empty-tab";
import { pickUp, type PickUpRow } from "./pick-up";

// Kept for the life of the window, as the agent list is.
const [history, setHistory] = createSignal<HistoryAgent[]>([]);

async function loadHistory(): Promise<void> {
    try {
        setHistory((await RpcApi.HistoryAgentsCommand(TabRpcClient, {})).agents);
    } catch (e) {
        console.warn("[empty-tab] couldn't read when the agents were last active", e);
    }
}

/** What the agent is on or did last: its status line, task or title. Empty when nothing says. */
function about(row: PickUpRow): string {
    const meta = row.block_id ? MOS.getObjectValue<Block>(MOS.makeORef("block", row.block_id))?.meta : undefined;
    const live = readLivePhrase(meta, Date.now());
    if (live?.source === "task" && !live.stale) return live.text;
    return readPaneSummary(meta) ?? live?.text ?? "";
}

function note(row: PickUpRow): string {
    if (row.state === "waiting") {
        const what = row.what || (row.block_id && waitingText(row.block_id)) || about(row);
        return what ? t("emptyTab.waitingWhat", { what }) : t("emptyTab.waiting");
    }
    const what = about(row);
    // Never an empty row, and "Ready" only when it is.
    if (row.state !== "working") {
        if (what) return what;
        if (row.cant === "signed_out") return t("unavailable.chip.signedOut");
        return row.cant === "limited" ? t("unavailable.chip.outOfQuota") : t("emptyTab.ready");
    }
    return what ? t("emptyTab.workingWhat", { what }) : t("emptyTab.working");
}

export function PickUp(props: { tabId: string }): JSX.Element {
    // Last-active times, read each time the tab comes on screen; the rows follow srv's events.
    createEffect(() => {
        if (atoms.activeTabId() === props.tabId) void loadHistory();
    });
    const list = createMemo(() => pickUp(attentionItems(), sharedAgentRuntime().rows(), knownAgents(), history()));
    const showFleet = () => void openDestination({ view: "swarm" }, { source: { kind: "person", via: "click" } });
    return (
        <Show when={list().rows.length > 0}>
            <section class="start-pickup" data-testid="empty-tab-pickup">
                <h2 class="start-heading">{t("emptyTab.pickUp")}</h2>
                <div class="start-rows">
                    {/* By position, so a row that changes keeps the keyboard focus. */}
                    <Index each={list().rows}>
                        {(row) => (
                            <Button
                                variant="row"
                                class={`start-row start-row--${row().state}`}
                                onClick={() => goToAgent({ agent_id: row().agent_id, name: row().name })}
                            >
                                <i class={`fa-solid ${row().state === "waiting" ? "fa-circle-question" : "fa-robot"}`} aria-hidden="true" />
                                <span class="start-row-name">{row().name}</span>
                                <span class="start-row-note" {...tip(note(row()))}>
                                    {note(row())}
                                </span>
                                <span class="start-row-time">
                                    {row().state === "working" ? t("emptyTab.now") : formatTimeAgo(row().at)}
                                </span>
                            </Button>
                        )}
                    </Index>
                </div>
                <Show when={list().moreWaiting > 0}>
                    <Button variant="link" onClick={showFleet}>
                        {t("emptyTab.moreWaiting", { count: list().moreWaiting })}
                    </Button>
                </Show>
            </section>
        </Show>
    );
}
