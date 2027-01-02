// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Google sign-in's Reconnect. It asks for what the sign-in had, except Gmail on a sign-in made before Gmail had a
// client of its own: srv refuses that. So once Google stops accepting such a sign-in, the rest is reconnected without
// Gmail, and one that held only Gmail is connected again as a Gmail connection of its own. A sign-in that still works
// is never asked for less than it has.

import { Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import type { Account } from "@/app/view/identity/identity-model";
import { googleAddress, SERVICES } from "./google-services";
import { GoogleServiceConnect } from "./GoogleServiceConnect";
import { createWriteHome } from "./GoogleServicesSection";
import { OAuthConnectPanel } from "./OAuthConnectPanel";
import { reconnectScopes, refusedSignIn } from "./oauth-account-state";

const GMAIL = SERVICES.find((x) => x.service === "gmail")!;
const GMAIL_PREFIX = "https://www.googleapis.com/auth/gmail.";

const isGmailScope = (scope: string): boolean => scope === "https://mail.google.com/" || scope.startsWith(GMAIL_PREFIX);

/** What a Reconnect of `account` has to do about its Gmail. */
function createReconnectPlan(account: () => Account) {
    const home = createWriteHome(account, () => GMAIL);
    const asked = () => reconnectScopes(account());
    const gmail = () => asked().filter(isGmailScope);
    const rest = () => asked().filter((s) => !isGmailScope(s));
    // Gmail held by a refused sign-in that can no longer be asked for it.
    const apart = () => home.ready() && home.own() && refusedSignIn(account().status) && gmail().length > 0;
    const gmailOnly = () => apart() && rest().length === 0;
    const there = () => home.connection()?.context.granted_scopes ?? [];
    // The address's Gmail connection already does everything this sign-in did: there is nothing left to reconnect.
    const moved = () => {
        const connection = home.connection();
        return gmailOnly() && !!connection && !refusedSignIn(connection.status) && gmail().every((s) => there().includes(s));
    };
    // A sign-in replaces what a connection was granted, so its own Gmail scopes are asked for again too.
    const forConnection = () => [...new Set([...gmail(), ...there().filter(isGmailScope)])];
    return { home, asked, rest, apart, gmailOnly, moved, forConnection };
}

function GmailMoved(props: { account: Account }): JSX.Element {
    return <div class="identity-detail-hint">{t("oauthAccount.gmailMoved", { address: googleAddress(props.account) })}</div>;
}

/** The Reconnect offer, or in its place that Gmail has moved and this sign-in has nothing left. */
export function GoogleReconnectOffer(props: { account: Account; children: JSX.Element }): JSX.Element {
    const plan = createReconnectPlan(() => props.account);
    return (
        <Show when={plan.moved()} fallback={props.children}>
            <GmailMoved account={props.account} />
        </Show>
    );
}

export function GoogleReconnect(props: {
    account: Account;
    onRunning?: (running: boolean) => void;
    onDone: () => void;
}): JSX.Element {
    const plan = createReconnectPlan(() => props.account);
    return (
        <Show when={plan.home.ready()}>
            <Show
                when={plan.gmailOnly()}
                fallback={
                    <>
                        <Show when={plan.apart()}>
                            <div class="identity-detail-hint">{t("oauthAccount.reconnectWithoutGmail")}</div>
                        </Show>
                        <OAuthConnectPanel
                            provider="google"
                            accountId={props.account.id}
                            scopes={plan.apart() ? plan.rest() : plan.asked()}
                            clientIdHint={props.account.context.oauth_client?.client_id}
                            autoStart
                            onRunning={(running) => props.onRunning?.(running)}
                            onConnected={() => props.onDone()}
                            onCancel={() => props.onDone()}
                        />
                    </>
                }
            >
                <Show when={!plan.moved()} fallback={<GmailMoved account={props.account} />}>
                    <div class="identity-detail-hint">
                        {t("googleServices.gmailSignInAgain", { address: googleAddress(props.account) })}
                    </div>
                    <GoogleServiceConnect
                        info={GMAIL}
                        scopes={plan.forConnection()}
                        accountId={plan.home.connection()?.id}
                        loginHint={googleAddress(props.account)}
                        onRunning={props.onRunning}
                        onClose={() => props.onDone()}
                    />
                </Show>
            </Show>
        </Show>
    );
}
