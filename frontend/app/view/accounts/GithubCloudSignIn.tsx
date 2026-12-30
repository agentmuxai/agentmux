// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Sign in to AgentMux Cloud to connect GitHub", with the Cloud sign-in itself (the same
// choices and flow as Settings → MuxBus). Shown in place of Connect while there is no
// Cloud sign-in; once signed in, the status turns connected and the Connect button is back.

import { onMount, Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { accountSignInOffered } from "@/app/store/server-caps";
import { useMuxBusStatus } from "./AgentMuxConnectPanel";
import { MuxBusCodeEntry, MuxBusSignInAddress } from "./muxbus-code-entry";
import { GITHUB_CLOUD_SIGN_IN_TEXT } from "./github-cloud-gate";
import { MuxBusSignInChoices } from "./muxbus-sign-in-choices";

export function GithubCloudSignIn(): JSX.Element {
    const muxbus = useMuxBusStatus();
    onMount(() => void muxbus.refresh());
    return (
        <div class="oauth-cloud-signin" role="status">
            <Show
                when={accountSignInOffered()}
                fallback={<div class="oauth-cloud-signin-text">{t("signin.github.workspaceUnavailable")}</div>}
            >
                <div class="oauth-cloud-signin-text">{GITHUB_CLOUD_SIGN_IN_TEXT}</div>
                <div class="oauth-cloud-signin-note">{t("signin.github.needsCloud")}</div>
                <MuxBusSignInChoices
                    identityProviders={muxbus.identityProviders()}
                    loading={muxbus.loading()}
                    disabled={!muxbus.isConfigured()}
                    label={t("signin.signIn")}
                    cancelLabel={t("signin.cancel")}
                    onSignIn={(provider) => void muxbus.connect(provider)}
                    onCancel={() => void muxbus.cancel()}
                />
                <MuxBusCodeEntry muxbus={muxbus} />
                <MuxBusSignInAddress muxbus={muxbus} class="oauth-cloud-signin-note" />
            </Show>
            <Show when={muxbus.error()}>
                {(error) => (
                    <div class="identity-form-error" role="alert">
                        {error()}
                    </div>
                )}
            </Show>
        </div>
    );
}
