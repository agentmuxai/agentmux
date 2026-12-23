// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings → Agents → Model servers of your own: the model servers on this computer or your private network that agents may
// use as a model route called local-NAME (`model:local_servers`). Only the person writes this setting: an agent may suggest a
// server, never add one, because the address is a way to reach another device through AgentMux. The route's side is
// crates/srv-core/src/backend/model_gateway/local_server.rs.

import { Button, TextInput } from "@/app/element/ui";
import { createSignal, For, Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { settingsAtom } from "@/app/store/global";
import { SettingRow, set } from "../settings-controls";
import { settingEntry } from "../settings-model";
import { draftProblem, LOCAL_SERVERS_KEY, sendsUnencrypted, serversOf, type LocalServer } from "./local-servers-model";

export const LOCAL_SERVERS_SETTING = settingEntry({
    id: "agents.local_model_servers",
    labelKey: "settings.agents.localServers.label",
    descriptionKey: "settings.agents.localServers.description",
    section: "agents",
    groupKey: "settings.agents.group.localServers",
    keywords: ["local", "ollama", "lm studio", "llama.cpp", "model server", "gpu", "local models", "own server", LOCAL_SERVERS_KEY],
});

function ServerRow(p: { server: LocalServer; onRemove: () => void }): JSX.Element {
    return (
        <div class="setting-presence">
            <span class="setting-text">{p.server.name}</span>
            <span class="setting-text setting-text--address">{p.server.url}</span>
            <Button aria-label={t("settings.agents.localServers.removeLabel", { name: p.server.name })} onClick={p.onRemove}>
                {t("settings.agents.localServers.remove")}
            </Button>
        </div>
    );
}

function AddServer(p: { servers: LocalServer[]; onAdd: (server: LocalServer) => void }): JSX.Element {
    const [name, setName] = createSignal("");
    const [address, setAddress] = createSignal("");
    const problem = () => draftProblem(name().trim(), address(), p.servers);
    const ready = () => name().trim() !== "" && address().trim() !== "" && problem() === null;
    const add = () => {
        if (!ready()) return;
        p.onAdd({ name: name().trim(), url: address().trim() });
        setName("");
        setAddress("");
    };
    return (
        <>
            <div class="setting-presence">
                <TextInput
                    class="setting-text"
                    aria-label={t("settings.agents.localServers.nameLabel")}
                    placeholder={t("settings.agents.localServers.namePlaceholder")}
                    spellcheck={false}
                    autocomplete="off"
                    value={name()}
                    onInput={(e) => setName(e.currentTarget.value)}
                    onKeyDown={(e) => e.key === "Enter" && add()}
                />
                <TextInput
                    class="setting-text setting-text--address"
                    aria-label={t("settings.agents.localServers.addressLabel")}
                    placeholder={t("settings.agents.localServers.addressPlaceholder")}
                    spellcheck={false}
                    autocomplete="off"
                    value={address()}
                    invalid={problem() !== null && address().trim() !== ""}
                    onInput={(e) => setAddress(e.currentTarget.value)}
                    onKeyDown={(e) => e.key === "Enter" && add()}
                />
                <Button tone="accent" disabled={!ready()} onClick={add}>
                    {t("settings.agents.localServers.add")}
                </Button>
            </div>
            <Show when={problem() !== null}>
                <div class="settings-config-error" role="alert">
                    {problem()}
                </div>
            </Show>
            <div class="setting-presence-note">{t("settings.agents.localServers.privacy")}</div>
            <Show when={problem() === null && sendsUnencrypted(address())}>
                <div class="setting-presence-note" role="status">
                    {t("settings.agents.localServers.plainHttp")}
                </div>
            </Show>
        </>
    );
}

export function LocalServers(): JSX.Element {
    const servers = () => serversOf((settingsAtom() as Record<string, unknown> | undefined)?.[LOCAL_SERVERS_KEY]);
    const write = (list: LocalServer[]) => set(LOCAL_SERVERS_KEY, list);
    return (
        <SettingRow
            settingKey={LOCAL_SERVERS_KEY}
            id={LOCAL_SERVERS_SETTING.id}
            label={LOCAL_SERVERS_SETTING.label}
            description={LOCAL_SERVERS_SETTING.description}
            stacked
            control={
                <div class="setting-local-servers">
                    <Show when={servers().length === 0}>
                        <div class="setting-presence-note">{t("settings.agents.localServers.empty")}</div>
                    </Show>
                    <For each={servers()}>{(server) => <ServerRow server={server} onRemove={() => write(servers().filter((s) => s.name !== server.name))} />}</For>
                    <AddServer servers={servers()} onAdd={(server) => write([...servers(), server])} />
                </div>
            }
        />
    );
}
