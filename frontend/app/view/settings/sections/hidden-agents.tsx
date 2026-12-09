// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Hidden from devices: the agents kept off paired devices (agentmux-mobile's
// SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07 §4.3). `viewer.agent-hidden`
// reads and writes the flag for one definition at a time, so the list is built
// by asking about each.

import { t } from "@/app/i18n/i18n";
import { Button, Select } from "@/app/element/ui";
import { createSignal, For, Show, type JSX } from "solid-js";

import { createDomainStore } from "@/app/store/domain-store";
import { RpcApi, type AgentDefinition } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { settingEntry, type SettingsIndexEntry } from "../settings-model";
import { sortByLastUsed } from "@/app/view/agent/agent-recency";

export const HIDDEN_AGENTS_SETTING = settingEntry({
    id: "devices.hidden_agents",
    labelKey: "settings.devices.hiddenAgents.label",
    descriptionKey: "settings.devices.hiddenAgents.description",
    section: "devices",
    keywords: ["hide", "hidden", "agent", "device", "mobile", "paired", "private", "watch", "viewer"],
});

const agentName = (agent: AgentDefinition) => agent.name || agent.slug || agent.id;

type HiddenData = { agents: AgentDefinition[]; hiddenIds: string[] };

// The flag has no list call, so it is asked per agent. The agents list changes with `agents:changed`,
// the flag with `agenthidden:changed`; either one reloads both.
const store = createDomainStore<HiddenData | null>({
    initial: null,
    events: ["AgentsChanged", "AgentHiddenChanged"],
    load: async () => {
        const list = await RpcApi.ListAgentDefinitionsCommand(TabRpcClient, { is_seeded: 0 });
        const flags = await Promise.all(
            list.map((a) => RpcApi.ViewerAgentHiddenCommand(TabRpcClient, { agent_id: a.id }).then((r) => r.hidden))
        );
        return { agents: list, hiddenIds: list.filter((_, i) => flags[i]).map((a) => a.id) };
    },
});

export function HiddenAgents(): JSX.Element {
    store.follow();
    const agents = () => store.data()?.agents ?? null;
    const hiddenIds = () => store.data()?.hiddenIds ?? [];
    const [pick, setPick] = createSignal("");
    const [busy, setBusy] = createSignal<string | null>(null);
    const [changeError, setChangeError] = createSignal<string | null>(null);
    const error = () => changeError() ?? (store.error() && t("settingsHidden.listFailed", { message: String(store.error()) }));

    const change = async (agent: AgentDefinition, hidden: boolean) => {
        setBusy(agent.id);
        try {
            const r = await RpcApi.ViewerAgentHiddenCommand(TabRpcClient, { agent_id: agent.id, hidden });
            const data = store.data();
            if (data) {
                const hiddenIds = [...data.hiddenIds.filter((id) => id !== agent.id), ...(r.hidden ? [agent.id] : [])];
                store.set({ ...data, hiddenIds });
            }
            setPick("");
            setChangeError(null);
        } catch (e) {
            setChangeError(t("settingsHidden.changeFailed", { agent: agentName(agent), message: e instanceof Error ? e.message : String(e) }));
        } finally {
            setBusy(null);
        }
    };

    const hiddenAgents = () => (agents() ?? []).filter((a) => hiddenIds().includes(a.id));
    const candidates = () => sortByLastUsed((agents() ?? []).filter((a) => !hiddenIds().includes(a.id)), agentName);
    const picked = () => candidates().find((a) => a.id === pick());

    return (
        <div id={`setting-${HIDDEN_AGENTS_SETTING.id}`} class="setting-row">
            <div class="setting-devices-description">{HIDDEN_AGENTS_SETTING.description}</div>
            <Show when={error()}>
                <div class="settings-config-error" role="alert">
                    {error()}
                </div>
            </Show>
            <Show
                when={agents()}
                fallback={
                    <Show when={!error()}>
                        <div class="setting-devices-empty">{t("settingsHidden.loading")}</div>
                    </Show>
                }
            >
                <Show
                    when={hiddenAgents().length > 0}
                    fallback={
                        <div class="setting-devices-empty">{t("settingsHidden.none")}</div>
                    }
                >
                    <ul class="setting-hidden-agents">
                        <For each={hiddenAgents()}>
                            {(agent) => (
                                <li class="setting-hidden-agent">
                                    <span class="setting-hidden-agent-name">{agentName(agent)}</span>
                                    <Button
                                        disabled={busy() === agent.id}
                                        aria-label={t("settingsHidden.removeAria", { agent: agentName(agent) })}
                                        onClick={() => change(agent, false)}
                                    >
                                        {t("settingsHidden.remove")}
                                    </Button>
                                </li>
                            )}
                        </For>
                    </ul>
                </Show>
                <Show when={candidates().length > 0}>
                    <div class="setting-hidden-agents-add">
                        <Select
                            ariaLabel={t("settingsHidden.agentAria")}
                            value={pick()}
                            onChange={setPick}
                            options={[
                                { value: "", label: t("settingsHidden.chooseAgent") },
                                ...candidates().map((a) => ({ value: a.id, label: agentName(a) })),
                            ]}
                        />
                        <Button
                            disabled={!picked() || busy() !== null}
                            onClick={() => {
                                const agent = picked();
                                if (agent) void change(agent, true);
                            }}
                        >
                            {t("settingsHidden.add")}
                        </Button>
                    </div>
                </Show>
            </Show>
        </div>
    );
}
