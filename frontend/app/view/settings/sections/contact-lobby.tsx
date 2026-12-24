// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Secure Lobby: message requests from people the person has not accepted,
// the contacts they did accept and the senders they blocked. A request's name
// and message are a stranger's words, so the section is the person's alone:
// agents' UI query, click and keys leave it out, and their screenshots mask it
// (crates/srv/src/server/app_api/contacts.rs refuses them the commands).

import { Button, ConfirmPanel, Select, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createResource, createSignal, For, Show, type JSX } from "solid-js";

import { createDomainStore } from "@/app/store/domain-store";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { ContactInfo } from "@/types/rpc/ContactInfo";
import type { ContactRequestInfo } from "@/types/rpc/ContactRequestInfo";
import type { ContactsView } from "@/types/rpc/ContactsView";
import { settingEntry } from "../settings-model";
import { ago } from "./pinned-senders";

export const LOBBY_SETTING = settingEntry({
    id: "devices.lobby",
    labelKey: "settings.devices.lobby.label",
    descriptionKey: "settings.devices.lobby.description",
    section: "devices",
    keywords: ["lobby", "request", "contact", "stranger", "accept", "block", "invite", "person", "message"],
});

// Nothing announces a new request yet, so the list is reloaded every half minute while it is open.
const store = createDomainStore<ContactsView | null>({
    initial: null,
    events: [],
    safetyPollMs: 30_000,
    load: () => RpcApi.ContactsViewCommand(TabRpcClient),
});

/** How long an accepted contact lasts, in days; "" for no end. The first is the default. */
const LASTS = ["365", "30", ""] as const;

/** The choices made on accepting a request, as a panel in its card. */
function AcceptPanel(props: {
    request: ContactRequestInfo;
    act: (call: () => Promise<ContactsView>) => Promise<boolean>;
    onClose: () => void;
}): JSX.Element {
    const [name, setName] = createSignal(props.request.name);
    const [agent, setAgent] = createSignal("");
    const [ceiling, setCeiling] = createSignal("coord");
    const [days, setDays] = createSignal<string>(LASTS[0]);
    const [missing, setMissing] = createSignal(false);
    const [agents] = createResource(async () =>
        (await RpcApi.ListAgentDefinitionsCommand(TabRpcClient)).map((a) => ({ value: a.name, label: a.name }))
    );

    // A contact reaches the agents the person names, so none is chosen for them.
    const accept = async () => {
        if (!agent() || !name().trim()) {
            setMissing(true);
            return;
        }
        const data = {
            request_id: props.request.id,
            name: name(),
            agents: [agent()],
            ceiling: ceiling(),
            ...(days() ? { days: Number(days()) } : {}),
        };
        if (await props.act(() => RpcApi.ContactsAcceptCommand(TabRpcClient, data))) props.onClose();
    };

    return (
        <ConfirmPanel
            title={t("settings.lobby.acceptTitle")}
            confirmLabel={t("settings.lobby.accept")}
            cancelLabel={t("settings.lobby.cancel")}
            onConfirm={accept}
            onCancel={props.onClose}
            operatorOnly
        >
            <div>{t("settings.lobby.noProof")}</div>
            <label class="setting-lobby-choice">
                {t("settings.lobby.name")}
                <TextInput value={name()} maxLength={64} onInput={(e) => setName(e.currentTarget.value)} />
            </label>
            <label class="setting-lobby-choice">
                {t("settings.lobby.agent")}
                <Select
                    value={agent()}
                    onChange={setAgent}
                    options={[{ value: "", label: t("settings.lobby.chooseAgent") }, ...(agents() ?? [])]}
                />
            </label>
            <label class="setting-lobby-choice">
                {t("settings.lobby.ceiling")}
                <Select
                    value={ceiling()}
                    onChange={setCeiling}
                    options={[
                        { value: "coord", label: t("settings.lobby.ceilingCoord") },
                        { value: "info", label: t("settings.lobby.ceilingInfo") },
                    ]}
                />
            </label>
            <label class="setting-lobby-choice">
                {t("settings.lobby.lasts")}
                <Select
                    value={days()}
                    onChange={setDays}
                    options={[
                        { value: "365", label: t("settings.lobby.lastsYear") },
                        { value: "30", label: t("settings.lobby.lastsMonth") },
                        { value: "", label: t("settings.lobby.lastsNoEnd") },
                    ]}
                />
            </label>
            <Show when={missing() && (!agent() || !name().trim())}>
                <div class="settings-config-error" role="alert">{t("settings.lobby.needNameAndAgent")}</div>
            </Show>
        </ConfirmPanel>
    );
}

function RequestCard(props: {
    request: ContactRequestInfo;
    now: number;
    busy: boolean;
    act: (call: () => Promise<ContactsView>) => Promise<boolean>;
}): JSX.Element {
    const [asking, setAsking] = createSignal<"accept" | "block" | null>(null);
    return (
        <li class="setting-pin setting-lobby-request">
            <div class="setting-pin-name">
                <bdi>{props.request.name}</bdi> <code class="setting-lobby-key">{props.request.fingerprint}</code>
                <Show when={props.request.invited}>
                    {" "}
                    <span class="setting-devices-muted">{t("settings.lobby.invited")}</span>
                </Show>
            </div>
            <div class="setting-devices-muted">
                {t("settings.lobby.received", { ago: ago(props.request.received_at, props.now) })}
                <Show when={props.request.from_sender > 1}> {t("settings.lobby.fromSender", { count: props.request.from_sender })}</Show>
            </div>
            {/* A stranger's words: plain text, never links, in a box of a few lines that scrolls. Runs of blank lines are closed up, so they can't push the words out of sight. */}
            <blockquote class="setting-lobby-intro" dir="auto">{props.request.intro.replace(/\n\s*\n(\s*\n)+/g, "\n\n")}</blockquote>
            <Show when={props.request.name_in_use}>
                <div class="setting-lobby-warning" role="status">{t("settings.lobby.nameInUse")}</div>
            </Show>
            <Show when={!asking()}>
                <span class="setting-pins-actions">
                    <Button disabled={props.busy} onClick={() => setAsking("accept")}>{t("settings.lobby.accept")}</Button>
                    <Button
                        disabled={props.busy}
                        onClick={() => props.act(() => RpcApi.ContactsIgnoreCommand(TabRpcClient, { request_id: props.request.id }))}
                    >
                        {t("settings.lobby.ignore")}
                    </Button>
                    <Button disabled={props.busy} onClick={() => setAsking("block")}>{t("settings.lobby.block")}</Button>
                </span>
            </Show>
            <Show when={asking() === "accept"}>
                <AcceptPanel request={props.request} act={props.act} onClose={() => setAsking(null)} />
            </Show>
            <Show when={asking() === "block"}>
                <ConfirmPanel
                    title={t("settings.lobby.blockTitle")}
                    confirmLabel={t("settings.lobby.block")}
                    cancelLabel={t("settings.lobby.cancel")}
                    onConfirm={async () => {
                        await props.act(() => RpcApi.ContactsBlockCommand(TabRpcClient, { instance_key: props.request.instance_key }));
                        setAsking(null);
                    }}
                    onCancel={() => setAsking(null)}
                    destructive
                    operatorOnly
                >
                    {t("settings.lobby.blockBody")}
                </ConfirmPanel>
            </Show>
        </li>
    );
}

function contactLine(contact: ContactInfo): string {
    return t(contact.ceiling === "coord" ? "settings.lobby.reachesCoord" : "settings.lobby.reachesInfo", {
        agents: contact.agents.join(", "),
    });
}

export function ContactLobby(): JSX.Element {
    store.follow();
    const view = store.data;
    const [changeError, setChangeError] = createSignal<string | null>(null);
    const error = () => changeError() ?? store.error();
    const [busy, setBusy] = createSignal(false);
    const now = () => Math.floor(Date.now() / 1000);

    const act = async (call: () => Promise<ContactsView>): Promise<boolean> => {
        setBusy(true);
        try {
            store.set(await call());
            setChangeError(null);
            return true;
        } catch (e) {
            setChangeError(e instanceof Error ? e.message : String(e));
            return false;
        } finally {
            setBusy(false);
        }
    };

    return (
        <div id={`setting-${LOBBY_SETTING.id}`} class="setting-row" data-operator-only="" data-agent-hidden="contact-lobby">
            <div class="setting-devices-description">{LOBBY_SETTING.description}</div>
            <Show when={error()}>
                <div class="settings-config-error" role="alert">
                    {error()}
                </div>
            </Show>
            <Show when={view()} fallback={<Show when={!error()}><div class="setting-devices-empty">{t("settings.pins.loading")}</div></Show>}>
                {(all) => (
                    <>
                        <Show when={all().requests.length > 0} fallback={<div class="setting-devices-empty">{t("settings.lobby.none")}</div>}>
                            <ul class="setting-pins">
                                <For each={all().requests.map((r) => r.id)}>
                                    {(id) => (
                                        // Keyed by id, so a reload does not close a card the person is filling in.
                                        <Show when={all().requests.find((r) => r.id === id)}>
                                            {(request) => <RequestCard request={request()} now={now()} busy={busy()} act={act} />}
                                        </Show>
                                    )}
                                </For>
                            </ul>
                        </Show>
                        <Show when={all().contacts.length > 0}>
                            <div class="setting-devices-muted setting-lobby-heading">{t("settings.lobby.contacts")}</div>
                            <ul class="setting-pins">
                                <For each={all().contacts}>
                                    {(contact) => (
                                        <li class="setting-pin">
                                            <div class="setting-pin-name"><bdi>{contact.name}</bdi> <code class="setting-lobby-key">{contact.fingerprint}</code></div>
                                            <div class="setting-devices-muted">{contactLine(contact)}</div>
                                            <span class="setting-pins-actions">
                                                <Button
                                                    disabled={busy()}
                                                    onClick={() => act(() => RpcApi.ContactsRevokeCommand(TabRpcClient, { instance_key: contact.instance_key }))}
                                                >
                                                    {t("settings.lobby.revoke")}
                                                </Button>
                                            </span>
                                        </li>
                                    )}
                                </For>
                            </ul>
                        </Show>
                        <Show when={all().blocked.length > 0}>
                            <div class="setting-devices-muted setting-lobby-heading">{t("settings.lobby.blocked")}</div>
                            <ul class="setting-pins">
                                <For each={all().blocked}>
                                    {(blocked) => (
                                        <li class="setting-pin">
                                            <div>{blocked.fingerprint}</div>
                                            <span class="setting-pins-actions">
                                                <Button
                                                    disabled={busy()}
                                                    onClick={() => act(() => RpcApi.ContactsUnblockCommand(TabRpcClient, { instance_key: blocked.instance_key }))}
                                                >
                                                    {t("settings.lobby.unblock")}
                                                </Button>
                                            </span>
                                        </li>
                                    )}
                                </For>
                            </ul>
                        </Show>
                    </>
                )}
            </Show>
        </div>
    );
}
