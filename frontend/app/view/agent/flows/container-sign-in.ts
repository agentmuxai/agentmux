// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A container agent's Claude sign-in from the pane: srv runs `claude auth login` in the agent's container, the pane shows
 * its link and takes the pasted code, and it says signed in only when the container itself does. No account is made on
 * this computer and its own sign-in is not run: the login belongs to the containers of the agent's account.
 */

import { t } from "@/app/i18n/i18n";
import type { ProviderDefinition } from "../providers";
import type { LoginConfirmation } from "./login-and-confirm";
import { loginBackend } from "./login-backend";
import { openOAuthBrowserPane } from "./open-oauth-pane";

/** srv gives the person ten minutes (`identity_auth_container_claude.rs`). */
const SIGN_IN_LIMIT_MS = 10 * 60_000;
const POLL_MS = 1000;

export interface ContainerSignInParams {
    provider: ProviderDefinition;
    blockId: string;
    loginId: string;
    setAuthUrl: (url: string | null) => void;
    log: (category: string, message: string, level?: "warn" | "error") => void;
    isCancelled: () => boolean;
    /** The link is up: the pane waits for the sign-in to end. */
    onWaiting: (deadlineMs: number) => void;
}

export async function signInToContainer(p: ContainerSignInParams): Promise<LoginConfirmation> {
    const gone: LoginConfirmation = { kind: "not-detected", stage: "inapp" };
    const started = await loginBackend().start({
        providerId: p.provider.id,
        cliPath: p.provider.cliCommand,
        loginArgs: p.provider.authLoginCommand,
        checkArgs: p.provider.authCheckCommand,
        authEnv: {},
        requiresTty: false,
        authConfigDirEnvVar: p.provider.authConfigDirEnvVar ?? "",
        containerBlockId: p.blockId,
        loginId: p.loginId,
    });
    // Another pane of the same account started while this one waited: srv serves both with one sign-in, so this one waits on.
    if (p.isCancelled()) return gone;
    const deadlineMs = Date.now() + SIGN_IN_LIMIT_MS;
    const mine = (await loginBackend().status().catch(() => undefined))?.sessionId;
    if (started && "url" in started) {
        p.setAuthUrl(started.url);
        if (!(await openOAuthBrowserPane(started.url, undefined))) {
            p.log("auth", "could not open a browser; copy the link from the box and open it", "warn");
        }
        p.onWaiting(deadlineMs);
    }
    while (!p.isCancelled() && Date.now() < deadlineMs) {
        try {
            const status = await loginBackend().status();
            // The page's one sign-in slot moved to another account's sign-in: this pane's is no longer the one asked about.
            if (mine !== undefined && status.sessionId !== mine) return gone;
            if (!status.active) {
                if (status.credential_changed) return { kind: "signed-in", email: null };
                return { kind: "error", message: status.error ?? t("containerSignIn.failed") };
            }
        } catch {
            // keep polling on transient RPC errors
        }
        await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS));
    }
    return gone;
}
