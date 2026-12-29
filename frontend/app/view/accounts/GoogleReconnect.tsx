// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Google sign-in's Reconnect. It asks for what the sign-in had, except Gmail on a sign-in made before Gmail had a
// client of its own: srv refuses that, so the rest is reconnected without it, and a sign-in that held only Gmail is
// connected again as a Gmail connection of its own.

import { Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import type { Account } from "@/app/view/identity/identity-model";
import { googleAddress, SERVICES } from "./google-services";
import { GoogleServiceConnect } from "./GoogleServiceConnect";
import { createWriteHome } from "./GoogleServicesSection";
import { OAuthConnectPanel } from "./OAuthConnectPanel";
import { reconnectScopes } from "./oauth-account-state";

const GMAIL = SERVICES.find((x) => x.service === "gmail")!;
const GMAIL_PREFIX = "https://www.googleapis.com/auth/gmail.";

const isGmailScope = (scope: string): boolean => scope === "https://mail.google.com/" || scope.startsWith(GMAIL_PREFIX);

export function GoogleReconnect(props: {
    account: Account;
    onRunning?: (running: boolean) => void;
    onDone: () => void;
}): JSX.Element {
    const home = createWriteHome(
        () => props.account,
        () => GMAIL,
    );
    const asked = () => reconnectScopes(props.account);
    const gmail = () => asked().filter(isGmailScope);
    const rest = () => asked().filter((s) => !isGmailScope(s));
    // Gmail held by a sign-in that can no longer be asked for it.
    const apart = () => home.own() && gmail().length > 0;
    return (
        <Show when={home.ready()}>
            <Show
                when={apart() && rest().length === 0}
                fallback={
                    <>
                        <Show when={apart()}>
                            <div class="identity-detail-hint">{t("oauthAccount.reconnectWithoutGmail")}</div>
                        </Show>
                        <OAuthConnectPanel
                            provider="google"
                            accountId={props.account.id}
                            scopes={apart() ? rest() : asked()}
                            clientIdHint={props.account.context.oauth_client?.client_id}
                            autoStart
                            onRunning={(running) => props.onRunning?.(running)}
                            onConnected={() => props.onDone()}
                            onCancel={() => props.onDone()}
                        />
                    </>
                }
            >
                <div class="identity-detail-hint">
                    {t("googleServices.gmailSignInAgain", { address: googleAddress(props.account) })}
                </div>
                <GoogleServiceConnect
                    info={GMAIL}
                    scopes={gmail()}
                    accountId={home.connection()?.id}
                    loginHint={googleAddress(props.account)}
                    onRunning={props.onRunning}
                    onClose={() => props.onDone()}
                />
            </Show>
        </Show>
    );
}
