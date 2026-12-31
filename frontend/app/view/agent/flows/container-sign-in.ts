// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A container agent's Claude sign-in from the pane: srv runs `claude auth login` in the agent's container, the pane shows
 * its link and takes the pasted code, and it says signed in only when the container itself does. No account is made on
 * this computer and its own sign-in is not run: the login belongs to the containers of the agent's account.
 *
 * Each pane keeps its own srv session, apart from the page's one slot for this computer's sign-ins (`login-backend.ts`):
 * another pane's sign-in, of this account or another, never answers for this one. Panes of one account are given the same
 * session by srv, which ends it only when the last of them cancels.
 */

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { ProviderDefinition } from "../providers";
import type { LoginConfirmation } from "./login-and-confirm";
import { openOAuthBrowserPane } from "./open-oauth-pane";

/** srv gives the person ten minutes (`identity_auth_container_claude.rs`), after the container is ready. */
const SIGN_IN_LIMIT_MS = 15 * 60_000;
const POLL_MS = 500;

export interface ContainerSignInParams {
    provider: ProviderDefinition;
    blockId: string;
    setAuthUrl: (url: string | null) => void;
    log: (category: string, message: string, level?: "warn" | "error") => void;
    isCancelled: () => boolean;
    /** The link is up: the pane waits for the sign-in to end. */
    onWaiting: (deadlineMs: number) => void;
}

/** The session behind each link on screen: where a code pasted under that link goes. */
const sessionsByUrl = new Map<string, string>();
/** The sign-in each pane asked for last: an earlier one of the same pane stops. */
const latest = new Map<string, symbol>();

/** How to hand a code pasted under `url` to its sign-in; undefined when the link is not a container's. */
export function containerCodeSubmitter(url: string | undefined): ((code: string) => Promise<void>) | undefined {
    const sessionId = url ? sessionsByUrl.get(url) : undefined;
    if (!sessionId) return undefined;
    return async (code) => {
        const r = await RpcApi.AuthSubmitCallbackCommand(TabRpcClient, { sessionId, callbackUrl: code });
        if (!r.success) throw new Error(r.error ?? t("containerSignIn.failed"));
    };
}

export async function signInToContainer(p: ContainerSignInParams): Promise<LoginConfirmation> {
    const mine = Symbol();
    latest.set(p.blockId, mine);
    const { sessionId } = await RpcApi.AuthStartCommand(TabRpcClient, {
        providerId: p.provider.id,
        cliPath: p.provider.cliCommand,
        authLoginArgs: p.provider.authLoginCommand,
        authCheckArgs: p.provider.authCheckCommand,
        authEnv: {},
        requiresTty: false,
        containerBlockId: p.blockId,
    });
    const deadlineMs = Date.now() + SIGN_IN_LIMIT_MS;
    let link: string | undefined;
    try {
        while (latest.get(p.blockId) === mine && !p.isCancelled() && Date.now() < deadlineMs) {
            try {
                const s = await RpcApi.AuthPollCommand(TabRpcClient, { sessionId });
                if (s.status === "success") return { kind: "signed-in", email: null };
                if (s.status === "failed") return { kind: "error", message: s.error };
                if (s.status === "url-available" && link === undefined && !p.isCancelled()) {
                    link = s.authUrl;
                    sessionsByUrl.set(link, sessionId);
                    p.setAuthUrl(link);
                    p.onWaiting(deadlineMs);
                    if (!(await openOAuthBrowserPane(link, undefined))) {
                        p.log("auth", "could not open a browser; copy the link from the box and open it", "warn");
                    }
                }
            } catch {
                // keep polling on transient RPC errors
            }
            await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS));
        }
        // Cancelled, or given up on: this pane leaves the sign-in, which srv ends when no other pane waits for it.
        await RpcApi.AuthCancelCommand(TabRpcClient, { sessionId }).catch(() => {});
        return { kind: "not-detected", stage: "inapp" };
    } finally {
        if (link !== undefined && latest.get(p.blockId) === mine) sessionsByUrl.delete(link);
    }
}
