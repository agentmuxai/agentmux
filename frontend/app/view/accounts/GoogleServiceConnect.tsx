// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A Google service's Connect (docs/specs/SPEC_CONNECTORS_ONE_LIST_2026_11_19.md §4.10): a sign-in that asks for just that
// service's scopes, so it makes a Google account with the service on. A service AgentMux's own Google client isn't approved
// for yet says so instead of offering a sign-in that srv would refuse, as a Google account's "Turn on" does. In a cloud
// workspace, where no Google sign-in can come back, it says that instead.
// reactive-coverage: one-shot the client's offer is fixed for a running srv, and the section is opened afresh each time

import { createResource, Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { serverCapIs } from "@/app/store/server-caps";
import { TabRpcClient } from "@/app/store/rpc-util";
import { gmailRunsOnEarlyClient, serviceOffered, type ServiceInfo } from "./google-services";
import { GmailEarlyNotice } from "./GmailEarlyNotice";
import { OAuthConnectPanel } from "./OAuthConnectPanel";

export function GoogleServiceConnect(props: {
    info: ServiceInfo;
    /** What to ask for (default: the service's read scopes), and the address to start on. */
    scopes?: string[];
    loginHint?: string;
    /** An account to ask for more, in place of a new one. */
    accountId?: string;
    /** Whether the person pressed to sign in (default). Off: the section only offers Connect. */
    autoStart?: boolean;
    /** Closes the section it opened in. None where it is part of a row: then only a started sign-in can be cancelled. */
    onClose?: () => void;
    /** Called as its sign-in starts running, and as it stops: cancelled, failed, succeeded or closed. */
    onRunning?: (running: boolean) => void;
    /** Takes the place of `onClose` once the sign-in succeeds: for a section that stays where it is. */
    onConnected?: () => void;
}): JSX.Element {
    // A client that can't be asked about leaves the answer to srv, which still refuses a service the build doesn't offer.
    const [client] = createResource(() => RpcApi.AccountOAuthClientGetCommand(TabRpcClient, { provider: "google" }).catch(() => null));
    const offered = () => serviceOffered(props.info, client()?.mode, client()?.offeredServices ?? null);
    // Gmail for early users runs on a client Google has not reviewed yet: the person is told before Google's own screen.
    const early = () => props.info.service === "gmail" && gmailRunsOnEarlyClient(client()?.mode, client()?.gmailEarly ?? null);
    // Early access being full stops new Gmail connections, not asking more of one already made.
    const open = () => !!props.accountId || client()?.gmailEarly?.open !== false;
    return (
        <Show
            when={!serverCapIs("page.access", "cloud-gateway")}
            fallback={
                <div class="accounts-add-status">
                    <p>{t("connectors.google.cloudWorkspace", { name: props.info.label })}</p>
                </div>
            }
        >
            <Show when={!client.loading}>
                <Show
                    when={offered()}
                    fallback={
                        <div class="accounts-add-status">
                            <p>{t("connectors.google.notOffered", { name: props.info.label })}</p>
                        </div>
                    }
                >
                    <div class="accounts-add-status">
                        <Show when={early()}>
                            <GmailEarlyNotice open={open()} />
                        </Show>
                        <Show when={!early() || open()}>
                            <OAuthConnectPanel
                                provider="google"
                                scopes={props.scopes ?? props.info.readScopes}
                                loginHint={props.loginHint}
                                accountId={props.accountId}
                                autoStart={(props.autoStart ?? true) && !early()}
                                onRunning={(running) => props.onRunning?.(running)}
                                onConnected={() => (props.onConnected ?? props.onClose)?.()}
                                onCancel={props.onClose && (() => props.onClose?.())}
                            />
                        </Show>
                    </div>
                </Show>
            </Show>
        </Show>
    );
}
