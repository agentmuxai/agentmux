// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * RetiredAgentsSection: the lost agents of the My Agents picker (SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES §9.5, step R1c).
 *
 * - **Retiring**: an agent whose 24 hour countdown runs, with the date it ends and why, and a Keep that stops it (anyone may
 *   keep an agent; it is not proposed again for 90 days). Always shown while there is one, because it asks for a look.
 * - **Retired**: a collapsed list of what was retired, each with a Restore that shows the agent in My Agents again.
 *
 * Neither block is drawn while there is nothing to show. Data: `agent.retire` with the step `retired`, read again on every
 * `agents:changed` (srv publishes it when a countdown starts, is kept, runs out or is restored), so nothing is polled.
 */
import { createSignal, For, onCleanup, Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui/Button";
import { t } from "@/app/i18n/i18n";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

/** One row of srv's record of a retirement (the fields this section reads). */
type Retirement = {
    agent_id: string;
    agent_name: string;
    reason: string;
    ends_at_ms: number;
    retired_at_ms: number | null;
};

type Lists = { retiring: Retirement[]; retired: Retirement[] };

const EMPTY: Lists = { retiring: [], retired: [] };

/** `ms` as the person's own date and time. */
function when(ms: number | null | undefined): string {
    return ms == null ? "" : new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

export const RetiredAgentsSection = (): JSX.Element => {
    const [lists, setLists] = createSignal<Lists>(EMPTY);
    const [expanded, setExpanded] = createSignal(false);
    const [failed, setFailed] = createSignal<string | null>(null);

    let cancelled = false;
    const load = async () => {
        try {
            const res = await RpcApi.AgentRetireCommand(TabRpcClient, { step: "retired" });
            const a = res?.answer as Partial<Lists> | undefined;
            if (!cancelled) setLists({ retiring: a?.retiring ?? [], retired: a?.retired ?? [] });
        } catch {
            // The picker works without this section: nothing is shown rather than a broken block.
            if (!cancelled) setLists(EMPTY);
        }
    };
    void load();
    const unsub = onMuxEvent(WpsEvent.AgentsChanged, () => void load());
    onCleanup(() => {
        cancelled = true;
        unsub();
    });

    const act = async (step: "retire_keep" | "retire_restore", row: Retirement) => {
        setFailed(null);
        try {
            await RpcApi.AgentRetireCommand(TabRpcClient, { step, agent: row.agent_id });
            await load();
        } catch (err) {
            setFailed(String((err as Error)?.message ?? err));
        }
    };

    return (
        <Show when={lists().retiring.length > 0 || lists().retired.length > 0}>
            <div class="agent-picker-retire" data-testid="agent-retire-section">
                <Show when={lists().retiring.length > 0}>
                    <div class="agent-picker-retire-title">{t("retire.retiringHeader", { n: String(lists().retiring.length) })}</div>
                    <div class="agent-picker-retire-body" data-testid="agent-retiring-list">
                        <For each={lists().retiring}>
                            {(row) => (
                                <div class="agent-picker-retire-row" data-testid={`agent-retiring-${row.agent_id}`}>
                                    <span class="agent-picker-retire-name">{row.agent_name}</span>
                                    <span class="agent-picker-retire-note">
                                        {t("retire.retiringOn", { when: when(row.ends_at_ms), reason: row.reason })}
                                    </span>
                                    <Button
                                        density="compact"
                                        onClick={() => void act("retire_keep", row)}
                                        data-testid={`agent-retire-keep-${row.agent_id}`}
                                        aria-label={t("retire.keepAria", { name: row.agent_name })}
                                    >
                                        {t("retire.keep")}
                                    </Button>
                                </div>
                            )}
                        </For>
                    </div>
                </Show>
                <Show when={lists().retired.length > 0}>
                    <Button
                        variant="row"
                        density="compact"
                        class="agent-picker-hidden-templates-header"
                        aria-expanded={expanded()}
                        onClick={() => setExpanded((v) => !v)}
                        data-testid="agent-retired-toggle"
                    >
                        <span class="agent-picker-hidden-templates-caret">{expanded() ? "▾" : "▸"}</span>
                        <span>{t("retire.retiredHeader", { n: String(lists().retired.length) })}</span>
                    </Button>
                    <Show when={expanded()}>
                        <div class="agent-picker-retire-body" data-testid="agent-retired-list">
                            <For each={lists().retired}>
                                {(row) => (
                                    <div class="agent-picker-retire-row" data-testid={`agent-retired-${row.agent_id}`}>
                                        <span class="agent-picker-retire-name">{row.agent_name}</span>
                                        <span class="agent-picker-retire-note">
                                            {t("retire.retiredOn", { when: when(row.retired_at_ms) })}
                                        </span>
                                        <Button
                                            density="compact"
                                            onClick={() => void act("retire_restore", row)}
                                            data-testid={`agent-retire-restore-${row.agent_id}`}
                                            aria-label={t("retire.restoreAria", { name: row.agent_name })}
                                        >
                                            {t("retire.restore")}
                                        </Button>
                                    </div>
                                )}
                            </For>
                        </div>
                    </Show>
                </Show>
                <Show when={failed()}>
                    <div class="agent-picker-retire-note" role="alert" data-testid="agent-retire-error">
                        {failed()}
                    </div>
                </Show>
            </div>
        </Show>
    );
};

RetiredAgentsSection.displayName = "RetiredAgentsSection";
