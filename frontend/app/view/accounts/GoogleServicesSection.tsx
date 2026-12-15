// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Google account's services in its details: each one's state and Turn on
// (an incremental consent for just its scopes), the agents bound to the
// account with their level on it, and what agents did with it
// (docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md §7, D7).

import { createResource, createSignal, For, onCleanup, Show, type JSX } from "solid-js";

import { Button, SegmentedControl } from "@/app/element/ui";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import type { Account } from "@/app/view/identity/identity-model";
import {
    callLine,
    canManageGrants,
    gmailIsOwnConnection,
    levelOptions,
    loadGmailEarly,
    loadGooglePanel,
    loadOfferedServices,
    pickDriveFiles,
    scopesState,
    serviceOffered,
    serviceState,
    SERVICES,
    setGoogleGrant,
    type GooglePanel,
    type GoogleService,
    type PanelAgent,
    type ServiceInfo,
} from "./google-services";
import { OAuthConnectPanel } from "./OAuthConnectPanel";
import { t } from "@/app/i18n/i18n";

/** Log lines shown before "Show all". */
const CALLS_SHOWN = 10;

export function GoogleServicesSection(props: { account: Account }): JSX.Element {
    const a = () => props.account;
    // The fetcher never rejects: a rejected resource throws on every read.
    // A failed load is data here, shown in place of the lists.
    const [loaded, { refetch }] = createResource(
        () => (canManageGrants() ? a().id : null),
        (id): Promise<{ panel: GooglePanel | null; error: string | null }> =>
            loadGooglePanel(id).then(
                (panel) => ({ panel, error: null }),
                (e) => ({ panel: null, error: e instanceof Error ? e.message : String(e) })
            )
    );
    onCleanup(onMuxEvent(WpsEvent.IdentityAccountsChanged, () => void refetch()));
    const panel = () => loaded()?.panel ?? null;
    const loadError = () => loaded()?.error ?? null;
    const [error, setError] = createSignal<string | null>(null);
    const [allCalls, setAllCalls] = createSignal(false);

    const setLevel = async (agent: PanelAgent, service: GoogleService, level: "read" | "write" | "off") => {
        setError(null);
        try {
            await setGoogleGrant(a().id, agent.agentId, service, level);
            await refetch();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    const calls = () => panel()?.calls ?? [];
    const agents = () => panel()?.agents ?? [];

    return (
        <>
            <div class="identity-detail-section">{t("googleServices.services")}</div>
            <For each={SERVICES}>{(info) => <ServiceRow account={a()} info={info} />}</For>

            <div class="identity-detail-section">{t("googleServices.agents")}</div>
            <Show
                when={canManageGrants()}
                fallback={<div class="identity-detail-hint">{t("googleServices.openDesktop")}</div>}
            >
                <Show
                    when={agents().length > 0}
                    fallback={
                        <Show when={panel()}>
                            <div class="identity-detail-hint">
                                {t("googleServices.noAgentBound")}
                            </div>
                        </Show>
                    }
                >
                    <For each={agents()}>
                        {(agent) => (
                            <For each={SERVICES}>
                                {(info) => (
                                    <div class="identity-detail-field">
                                        <span class="identity-detail-label">
                                            {agent.name || agent.agentId}: {info.label}
                                        </span>
                                        <SegmentedControl
                                            density="compact"
                                            ariaLabel={t("googleServices.levelFor", { service: info.label, agent: agent.name || agent.agentId })}
                                            options={levelOptions(info)}
                                            value={agent.levels[info.service] ?? "off"}
                                            onChange={(v) => void setLevel(agent, info.service, v)}
                                        />
                                    </div>
                                )}
                            </For>
                        )}
                    </For>
                </Show>
                <Show when={error() ?? loadError()}>
                    {(e) => (
                        <div class="identity-form-error" role="alert">
                            {e()}
                        </div>
                    )}
                </Show>

                <div class="identity-detail-section">{t("googleServices.activity")}</div>
                <Show when={calls().length > 0} fallback={<div class="identity-detail-hint">{t("googleServices.noActivity")}</div>}>
                    <For each={allCalls() ? calls() : calls().slice(0, CALLS_SHOWN)}>
                        {(c) => (
                            <div class="identity-detail-field">
                                <span class="identity-detail-label">{new Date(c.at).toLocaleString()}</span>
                                <span class="identity-detail-value">
                                    {callLine(c)}
                                    {c.outcome === "ok" ? "" : `: ${c.outcome}`}
                                </span>
                            </div>
                        )}
                    </For>
                    <Show when={!allCalls() && calls().length > CALLS_SHOWN}>
                        <div class="identity-key-actions">
                            <Button density="compact" onClick={() => setAllCalls(true)}>
                                {t("googleServices.showAll", { count: String(calls().length) })}
                            </Button>
                        </div>
                    </Show>
                </Show>
            </Show>
        </>
    );
}

/** "Give agents files from Drive…": Google's file picker, in the browser, for this account. */
function DrivePicker(props: { account: Account }): JSX.Element {
    const [picking, setPicking] = createSignal(false);
    const [gave, setGave] = createSignal<number | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    let cancelled = false;
    const pick = async () => {
        cancelled = false;
        setError(null);
        setGave(null);
        setPicking(true);
        try {
            const ids = await pickDriveFiles(props.account.id, () => cancelled);
            if (!cancelled) setGave(ids.length);
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        } finally {
            setPicking(false);
        }
    };
    return (
        <>
            <div class="identity-key-actions">
                <Show
                    when={picking()}
                    fallback={
                        <Button density="compact" onClick={() => void pick()}>
                            {t("googleServices.giveFiles")}
                        </Button>
                    }
                >
                    <span class="identity-detail-hint">{t("googleServices.choosingFiles")}</span>
                    <Button density="compact" onClick={() => (cancelled = true)}>
                        {t("googleServices.cancel")}
                    </Button>
                </Show>
            </div>
            <Show when={gave() !== null}>
                <div class="identity-detail-hint">
                    {gave() === 0 ? t("googleServices.noFilesPicked") : t("googleServices.gaveFiles", { count: gave() ?? 0 })}
                </div>
            </Show>
            <Show when={error()}>
                {(e) => (
                    <div class="identity-form-error" role="alert">
                        {e()}
                    </div>
                )}
            </Show>
        </>
    );
}

function ServiceRow(props: { account: Account; info: ServiceInfo }): JSX.Element {
    const [turningOn, setTurningOn] = createSignal(false);
    // What AgentMux's own client may ask for in this build: the rest are "Coming soon" (Phase B spec §8).
    const [offered] = createResource(loadOfferedServices);
    const [early] = createResource(loadGmailEarly);
    const state = () => serviceState(props.info, props.account.context.granted_scopes ?? []);
    const stateText = () => ({ on: t("googleServices.stateOn"), partly: t("googleServices.statePartly"), off: t("googleServices.stateOff") })[state()];
    // A service Google hasn't approved for AgentMux's own client yet has no switch.
    const comingSoon = () =>
        state() !== "on" && !serviceOffered(props.info, props.account.context.oauth_client?.mode, offered() ?? null);
    // Gmail for early users runs on a client of its own, so it is never turned on here: it is a connection of its own.
    const ownConnection = () =>
        state() !== "on" &&
        gmailIsOwnConnection(props.info, early() ?? null, props.account.context.oauth_client?.mode, props.account.context.oauth_client?.client_id);
    return (
        <>
            <div class="identity-detail-field">
                <span class="identity-detail-label">{props.info.label}</span>
                <span class="identity-detail-value">{stateText()}</span>
            </div>
            <div class="identity-detail-hint">{props.info.line}</div>
            <Show when={ownConnection()}>
                <div class="identity-detail-hint">{t("googleServices.gmailOwnConnection")}</div>
            </Show>
            <Show when={props.info.service === "drive" && state() === "on" && canManageGrants()}>
                <DrivePicker account={props.account} />
            </Show>
            <Show when={comingSoon()}>
                <div class="identity-detail-hint">{t("googleServices.comingSoon")}</div>
            </Show>
            <Show when={props.info.write && state() === "on"}>
                <WriteRow account={props.account} info={props.info} />
            </Show>
            <Show
                when={turningOn()}
                fallback={
                    <Show when={state() !== "on" && !comingSoon() && !ownConnection()}>
                        <div class="identity-key-actions">
                            <Button density="compact" tone="accent" onClick={() => setTurningOn(true)}>
                                {state() === "off" ? t("googleServices.turnOn", { service: props.info.label }) : t("googleServices.askAgain", { service: props.info.label })}
                            </Button>
                        </div>
                    </Show>
                }
            >
                <OAuthConnectPanel
                    provider={props.account.provider}
                    accountId={props.account.id}
                    scopes={props.info.readScopes}
                    clientIdHint={props.account.context.oauth_client?.client_id}
                    autoStart
                    onConnected={() => setTurningOn(false)}
                    onCancel={() => setTurningOn(false)}
                />
            </Show>
        </>
    );
}

/** A service's write level: its own consent (more scopes), asked for only when the person allows it. */
function WriteRow(props: { account: Account; info: ServiceInfo }): JSX.Element {
    const [turningOn, setTurningOn] = createSignal(false);
    const write = () => props.info.write!;
    const state = () => scopesState(write().scopes, props.account.context.granted_scopes ?? []);
    const stateText = () => ({ on: t("googleServices.stateOn"), partly: t("googleServices.statePartly"), off: t("googleServices.stateOff") })[state()];
    return (
        <>
            <div class="identity-detail-field">
                <span class="identity-detail-label">{write().label}</span>
                <span class="identity-detail-value">{stateText()}</span>
            </div>
            <div class="identity-detail-hint">{write().line}</div>
            <Show
                when={turningOn()}
                fallback={
                    <Show when={state() !== "on"}>
                        <div class="identity-key-actions">
                            <Button density="compact" tone="accent" onClick={() => setTurningOn(true)}>
                                {state() === "off" ? t("googleServices.allowWrite", { service: write().label.toLowerCase() }) : t("googleServices.askAgain", { service: write().label.toLowerCase() })}
                            </Button>
                        </div>
                    </Show>
                }
            >
                <OAuthConnectPanel
                    provider={props.account.provider}
                    accountId={props.account.id}
                    scopes={write().scopes}
                    clientIdHint={props.account.context.oauth_client?.client_id}
                    autoStart
                    onConnected={() => setTurningOn(false)}
                    onCancel={() => setTurningOn(false)}
                />
            </Show>
        </>
    );
}
