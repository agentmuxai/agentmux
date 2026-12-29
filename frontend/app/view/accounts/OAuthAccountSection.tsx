// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The sign-in part of a service-OAuth account's details: the client it was
// connected with, what was granted, why it stopped, and Reconnect, which
// re-runs the consent for what the account had
// (docs/specs/SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md §7
// "Status on the card"). A Google account's services and who may use them
// follow (GoogleServicesSection).

import { createEffect, createSignal, on, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { PROVIDER_LABELS, refreshAccountCache, type Account } from "@/app/view/identity/identity-model";
import {
    canReconnect,
    clientModeTag,
    githubConnectedAs,
    githubGrantIsGone,
    isBrokeredGithub,
    isServiceOAuthAccount,
    oauthNote,
    partlyGrantedLine,
    pendingReconnectRequest,
    reconnectScopes,
    refusedSignIn,
    scopeLabel,
    takeReconnectRequest,
} from "./oauth-account-state";
import { githubAppCan, githubAppCannot } from "./github-account-copy";
import { GithubInstallationsSection } from "./GithubInstallationsSection";
import { GoogleReconnect, GoogleReconnectOffer } from "./GoogleReconnect";
import { GoogleServicesSection } from "./GoogleServicesSection";
import { OAuthConnectPanel } from "./OAuthConnectPanel";
import { t } from "@/app/i18n/i18n";

export function OAuthAccountSection(props: {
    account: Account;
    /** False where the Google services have their own rows (the Google tile). */
    services?: boolean;
    /** Called as its Reconnect starts running, and as it stops. */
    onRunning?: (running: boolean) => void;
}): JSX.Element {
    return (
        <Show when={isServiceOAuthAccount(props.account)}>
            <SignInDetails account={props.account} services={props.services} onRunning={props.onRunning} />
        </Show>
    );
}

function SignInDetails(props: {
    account: Account;
    services?: boolean;
    onRunning?: (running: boolean) => void;
}): JSX.Element {
    const a = () => props.account;
    const provider = () => PROVIDER_LABELS[a().provider] ?? a().provider;
    const [reconnecting, setReconnecting] = createSignal(false);
    // A Reconnect clicked on the card starts here, where the prompt shows.
    createEffect(() => {
        if (pendingReconnectRequest() === a().id && takeReconnectRequest(a().id)) setReconnecting(true);
    });
    const note = () => oauthNote(a().id);
    // A GitHub grant that was revoked on GitHub shows here as needing a reconnect: ask the broker
    // once when the details open, and srv marks the account if it is gone.
    createEffect(
        on(
            () => a().id,
            () => {
                if (!isBrokeredGithub(a()) || a().status === "needs_reauth") return;
                void RpcApi.GithubConnectionCommand(TabRpcClient, {})
                    .then((c) => {
                        if (githubGrantIsGone(c)) return refreshAccountCache();
                    })
                    .catch(() => {});
            },
        ),
    );
    const granted = () => [...new Set((a().context.granted_scopes ?? []).map(scopeLabel))];

    return (
        <>
            <div class="identity-detail-section">{t("oauthAccount.signIn", { provider: provider() })}</div>
            <Show when={githubConnectedAs(a())}>
                {(who) => <Field label={t("oauthAccount.connectedAs")} value={who()} />}
            </Show>
            <Field label={t("oauthAccount.client")} value={clientModeTag(a()) ?? "AgentMux"} />
            <Show when={a().context.oauth_client?.client_id}>
                {(id) => <Field label={t("oauthAccount.clientId")} value={id()} />}
            </Show>
            <Show when={granted().length > 0}>
                <Field label={t("oauthAccount.allowed")} value={granted().join(", ")} />
            </Show>
            <Show when={partlyGrantedLine(note()?.missingScopes ?? [])}>
                {(line) => <div class="identity-form-warning">{line()}</div>}
            </Show>
            <Show when={note()?.blocked}>
                {(error) => (
                    <div class="identity-form-error" role="alert">
                        <div class="oauth-error-title">{t("oauthConnect.blocked")}</div>
                        {error()}
                    </div>
                )}
            </Show>
            <Show when={refusedSignIn(a().status) && !note()?.blocked}>
                <div class="identity-form-warning">
                    {t("oauthAccount.reconnectNeeded", { provider: provider() })}
                </div>
            </Show>
            <Show
                when={reconnecting()}
                fallback={
                    <Show when={canReconnect(a())}>
                        <ReconnectOffer account={a()} onReconnect={() => setReconnecting(true)} />
                    </Show>
                }
            >
                <ReconnectPanel account={a()} onRunning={props.onRunning} onDone={() => setReconnecting(false)} />
            </Show>
            <Show when={a().provider === "google" && props.services !== false}>
                <GoogleServicesSection account={a()} />
            </Show>
            <Show when={isBrokeredGithub(a()) && a().status !== "needs_reauth"}>
                <div class="identity-detail-hint">{githubAppCan()}</div>
                <div class="identity-detail-hint">{githubAppCannot()}</div>
                <GithubInstallationsSection />
            </Show>
        </>
    );
}

function ReconnectOffer(props: { account: Account; onReconnect: () => void }): JSX.Element {
    const button = () => (
        <div class="identity-key-actions">
            <Button tone="accent" icon="rotate-right" onClick={() => props.onReconnect()}>
                {t("oauthAccount.reconnect")}
            </Button>
        </div>
    );
    return (
        <Show when={props.account.provider === "google"} fallback={button()}>
            <GoogleReconnectOffer account={props.account}>{button()}</GoogleReconnectOffer>
        </Show>
    );
}

/** The sign-in a Reconnect runs: a Google one has its own, which leaves out what can't be asked of it. */
function ReconnectPanel(props: { account: Account; onRunning?: (running: boolean) => void; onDone: () => void }): JSX.Element {
    const a = () => props.account;
    return (
        <Show
            when={a().provider === "google"}
            fallback={
                <OAuthConnectPanel
                    provider={a().provider}
                    accountId={a().id}
                    scopes={reconnectScopes(a())}
                    clientIdHint={a().context.oauth_client?.client_id}
                    useBuiltinClient={isBrokeredGithub(a())}
                    autoStart
                    onRunning={(running) => props.onRunning?.(running)}
                    onConnected={() => props.onDone()}
                    onCancel={() => props.onDone()}
                />
            }
        >
            <GoogleReconnect account={a()} onRunning={props.onRunning} onDone={props.onDone} />
        </Show>
    );
}

function Field(props: { label: string; value: string }): JSX.Element {
    return (
        <div class="identity-detail-field">
            <span class="identity-detail-label">{props.label}</span>
            <span class="identity-detail-value">{props.value}</span>
        </div>
    );
}
