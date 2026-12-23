// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The sign-in part of an agent CLI's account details (Claude Code's, Codex's): when the provider no longer accepts the
// login it says so, and Reconnect runs the CLI's login again in the account's own directory
// (SPEC_CONNECTORS_EVERY_WAY_TO_CONNECT_2026_11_14.md §4.3). The account keeps its id, so the agents bound to it keep it.
// A service sign-in's details are OAuthAccountSection.

import { createEffect, createSignal, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { PROVIDERS } from "@/app/view/agent/providers/catalog";
import type { Account } from "@/app/view/identity/identity-model";
import { canReconnect, cliSignInOf, pendingReconnectRequest, takeReconnectRequest } from "./oauth-account-state";
import { ProviderLoginPanel } from "./ProviderLoginPanel";
import { t } from "@/app/i18n/i18n";

export function CliSignInSection(props: { account: Account }): JSX.Element {
    // Keyed on the provider, not on what `cliSignInOf` answers: that is a new object each time, and a remount would end
    // a sign-in running here.
    return (
        <Show when={cliSignInOf(props.account)?.provider} keyed>
            {(provider) => {
                const { brand } = cliSignInOf(props.account)!;
                return <CliSignInDetails account={props.account} brand={brand} provider={provider} />;
            }}
        </Show>
    );
}

function CliSignInDetails(props: { account: Account; brand: string; provider: string }): JSX.Element {
    const a = () => props.account;
    const [reconnecting, setReconnecting] = createSignal(false);
    // A Reconnect clicked on the card starts here, where the sign-in shows.
    createEffect(() => {
        if (canReconnect(a()) && pendingReconnectRequest() === a().id && takeReconnectRequest(a().id)) setReconnecting(true);
    });

    return (
        <Show when={canReconnect(a()) || reconnecting()}>
            <div class="identity-detail-section">{t("cliSignIn.signIn", { brand: props.brand })}</div>
            <Show when={!reconnecting()}>
                <div class="identity-form-warning">
                    {t("cliSignIn.reconnectNeeded", { brand: props.brand })}
                </div>
            </Show>
            <Show
                when={reconnecting()}
                fallback={
                    <div class="identity-key-actions">
                        <Button tone="accent" icon="rotate-right" onClick={() => setReconnecting(true)}>
                            {t("cliSignIn.reconnect")}
                        </Button>
                    </div>
                }
            >
                <ProviderLoginPanel
                    inline
                    provider={PROVIDERS[props.provider]}
                    brand={props.brand}
                    existingAccountId={a().id}
                    onSignedIn={() => setReconnecting(false)}
                    onClose={() => setReconnecting(false)}
                />
            </Show>
        </Show>
    );
}

CliSignInSection.displayName = "CliSignInSection";
