// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which OAuth client a connect runs with (D8 and §7 of
// docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md): the
// client saved in the keychain, or the BYO fields once, with the console
// steps. srv never sends the secret back; it lives only in its input here.

import { createSignal, For, Show, type Accessor, type JSX } from "solid-js";

import { Button, Pill, SegmentedControl, TextInput } from "@/app/element/ui";
import { openLink } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AccountOAuthClientInfo } from "@/types/rpc/AccountOAuthClientInfo";
import { clientModeLabel } from "./oauth-account-state";
import { byoSecretRequired, needsByo, type OAuthServiceInfo } from "./oauth-catalog";
import { t } from "@/app/i18n/i18n";

type ClientMode = "byo" | "workspace";

/** The client part of an `account.oauth.start` request. */
export interface OAuthClientFields {
    clientId?: string;
    clientSecret?: string;
    clientMode?: ClientMode;
    /** Run with AgentMux's own client even if the person saved one (the GitHub App choice). */
    useBuiltinClient?: boolean;
}

export interface OAuthClientState {
    /** srv's answer is in (or failed): the panel knows what to show. */
    loaded: Accessor<boolean>;
    info: Accessor<AccountOAuthClientInfo | null>;
    /** The BYO fields are showing. */
    showFields: Accessor<boolean>;
    /** The client fields for the request, or the sentence that's missing. */
    requestFields: () => { fields: OAuthClientFields } | { error: string };
    /** Empty the secret input, once the flow has it. */
    clearSecret: () => void;
}

/**
 * Reads the saved client once and keeps the BYO inputs. `clientIdHint`
 * prefills the client id (a reconnect whose saved client was forgotten). `builtinOnly` is a connect
 * that must run with AgentMux's own client whatever the person saved: no client is shown and the
 * request asks for AgentMux's.
 */
export function createOAuthClientState(svc: OAuthServiceInfo, clientIdHint?: string, builtinOnly = false) {
    const [info, setInfo] = createSignal<AccountOAuthClientInfo | null>(null);
    const [loaded, setLoaded] = createSignal(false);
    const [changing, setChanging] = createSignal(false);
    const [clientId, setClientId] = createSignal(clientIdHint ?? "");
    const [clientSecret, setClientSecret] = createSignal("");
    const [mode, setMode] = createSignal<ClientMode>("byo");
    const [forgetting, setForgetting] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);

    const load = async () => {
        try {
            setInfo(await RpcApi.AccountOAuthClientGetCommand(TabRpcClient, { provider: svc.provider }));
        } catch {
            // Unknown: the fields show, and a connect with them still works.
            setInfo(null);
        } finally {
            setLoaded(true);
        }
    };
    void load();

    const saved = () => info()?.saved === true;
    const showFields = () =>
        loaded() && !svc.hidesClient && !builtinOnly && (changing() || (!saved() && needsByo(svc, info()?.builtinAvailable)));

    const forget = async () => {
        setForgetting(true);
        setError(null);
        try {
            await RpcApi.AccountOAuthClientClearCommand(TabRpcClient, { provider: svc.provider });
            setChanging(false);
            await load();
        } catch (e) {
            setError(`Couldn't forget the client: ${(e as Error)?.message ?? String(e)}`);
        } finally {
            setForgetting(false);
        }
    };

    const requestFields = (): { fields: OAuthClientFields } | { error: string } => {
        if (builtinOnly) return { fields: { useBuiltinClient: true } };
        if (!showFields()) return { fields: {} };
        const id = clientId().trim();
        const secret = clientSecret().trim();
        if (!id) return { error: "Client ID is required" };
        if (byoSecretRequired(svc) && !secret) return { error: "Client secret is required" };
        return {
            fields: {
                clientId: id,
                clientSecret: secret || undefined,
                clientMode: svc.workspaceMode ? mode() : undefined,
            },
        };
    };

    const state: OAuthClientState = {
        loaded,
        info,
        showFields,
        requestFields,
        clearSecret: () => setClientSecret(""),
    };
    const view = {
        svc,
        saved,
        builtinOnly,
        changing,
        setChanging,
        clientId,
        setClientId,
        clientSecret,
        setClientSecret,
        mode,
        setMode,
        forgetting,
        forget,
        error,
    };
    return { state, view };
}

type ClientView = ReturnType<typeof createOAuthClientState>["view"];

/** A provider that shows no client fields, in a build with no client of AgentMux's own and none saved:
 *  nothing to type and nothing to press (Phase B spec §9). Unknown until srv has answered. */
export function clientUnavailable(svc: OAuthServiceInfo, info: AccountOAuthClientInfo | null): boolean {
    return svc.hidesClient === true && info != null && !info.saved && !info.builtinAvailable;
}

/** The client, then Connect (or why there is none) and Cancel. */
export function ConnectRow(props: {
    client: ReturnType<typeof createOAuthClientState>;
    unavailable: boolean;
    busy: boolean;
    label: string;
    reconnect: boolean;
    onConnect: () => void;
    onCancel?: () => void;
}): JSX.Element {
    return (
        <>
            <OAuthClientSection client={props.client} />
            <Show when={props.unavailable}>
                <div class="oauth-byo-note">ⓘ {t("oauthClient.unavailable", { label: props.label })}</div>
            </Show>
            <div class="identity-key-actions">
                <Show when={!props.unavailable}>
                    <Button
                        tone="accent"
                        class="identity-btn identity-btn-primary"
                        disabled={props.busy || !props.client.state.loaded()}
                        onClick={props.onConnect}
                    >
                        {props.busy ? t("oauthClient.starting") : props.reconnect ? t("oauthClient.reconnect") : t("oauthClient.connect", { label: props.label })}
                    </Button>
                </Show>
                <Show when={props.onCancel}>
                    <Button class="identity-btn identity-btn-secondary" onClick={() => props.onCancel?.()}>
                        {t("oauthClient.cancel")}
                    </Button>
                </Show>
            </div>
        </>
    );
}

export function OAuthClientSection(props: { client: ReturnType<typeof createOAuthClientState> }): JSX.Element {
    const s = props.client.state;
    const v: ClientView = props.client.view;
    return (
        <Show when={s.loaded()} fallback={<div class="oauth-waiting">{t("oauthClient.checking")}</div>}>
            <Show when={v.error()}>
                <div class="identity-form-error">{v.error()}</div>
            </Show>
            <Show when={v.saved() && !v.changing() && !v.svc.hidesClient && !v.builtinOnly}>
                <div class="oauth-saved-client">
                    <span>{t("oauthClient.usingSaved")}</span>
                    <code class="oauth-client-id">{s.info()?.clientId}</code>
                    <Pill>{clientModeLabel(s.info()?.mode)}</Pill>
                </div>
                <div class="identity-key-actions">
                    <Button density="compact" onClick={() => v.setChanging(true)}>
                        {t("oauthClient.useDifferent")}
                    </Button>
                    <Button density="compact" tone="danger" busy={v.forgetting()} onClick={() => v.forget()}>
                        {t("oauthClient.forget")}
                    </Button>
                </div>
            </Show>
            <Show when={s.showFields()}>
                <ByoFields view={v} />
            </Show>
        </Show>
    );
}

function ByoFields(props: { view: ClientView }): JSX.Element {
    const v = props.view;
    const svc = v.svc;
    return (
        <>
            <div class="oauth-byo-note">
                <Show
                    when={svc.consoleSteps}
                    fallback={<>ⓘ {svc.byoHint ?? t("oauthClient.byoHint")}</>}
                >
                    {(steps) => (
                        <ol class="oauth-steps">
                            <For each={steps()}>{(step) => <li>{step}</li>}</For>
                        </ol>
                    )}
                </Show>
                <Show when={svc.consoleUrl}>
                    {" "}
                    <a
                        class="oauth-link"
                        href="#"
                        onClick={(e) => {
                            e.preventDefault();
                            openLink(svc.consoleUrl!);
                        }}
                    >
                        {t("oauthClient.openConsole")}
                    </a>
                </Show>
            </div>
            <Show when={svc.workspaceMode}>
                <div class="identity-form-field">
                    <label class="identity-form-label">{t("oauthClient.clientType")}</label>
                    <SegmentedControl<ClientMode>
                        ariaLabel={t("oauthClient.clientType")}
                        density="compact"
                        value={v.mode()}
                        onChange={v.setMode}
                        options={[
                            { value: "byo", label: t("oauthClient.modeByo") },
                            { value: "workspace", label: t("oauthClient.modeWorkspace") },
                        ]}
                    />
                </div>
                <Show when={v.mode() === "workspace"}>
                    <div class="oauth-waiting">
                        {t("oauthClient.workspaceNote")}
                    </div>
                </Show>
            </Show>
            <div class="identity-form-field">
                <label class="identity-form-label">{t("oauthClient.clientId")}</label>
                <TextInput
                    class="identity-input"
                    type="text"
                    value={v.clientId()}
                    onInput={(e) => v.setClientId(e.currentTarget.value)}
                    placeholder={svc.provider === "google" ? "1234-abc.apps.googleusercontent.com" : "Iv1.0123456789abcdef"}
                />
            </div>
            <Show when={byoSecretRequired(svc)}>
                <div class="identity-form-field">
                    <label class="identity-form-label">{t("oauthClient.clientSecret")}</label>
                    <TextInput
                        class="identity-input"
                        type="password"
                        autocomplete="off"
                        value={v.clientSecret()}
                        onInput={(e) => v.setClientSecret(e.currentTarget.value)}
                        placeholder={t("oauthClient.secretPlaceholder")}
                    />
                </div>
            </Show>
            <Show when={v.saved()}>
                <div class="identity-key-actions">
                    <Button density="compact" onClick={() => v.setChanging(false)}>
                        {t("oauthClient.useSaved")}
                    </Button>
                </div>
            </Show>
        </>
    );
}
