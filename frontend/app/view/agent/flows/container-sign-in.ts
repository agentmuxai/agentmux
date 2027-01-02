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

/** Longer than srv waits at either stage: a slow first start of the container, then the person's ten minutes. srv says when it is over. */
const SIGN_IN_LIMIT_MS = 30 * 60_000;
/** What the person has once the link is up, as srv counts it. */
const PERSON_LIMIT_MS = 10 * 60_000;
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

/** The session behind each link: where a code pasted under that link goes. A link is one sign-in's alone, and panes that
 *  share the sign-in share it, so an entry is never taken away under another pane. */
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
    let deadlineMs = Date.now() + SIGN_IN_LIMIT_MS;
    let link: string | undefined;
    // The link and the code box go with the sign-in they belong to, unless the pane has started another since.
    const ended = (result: LoginConfirmation): LoginConfirmation => {
        if (latest.get(p.blockId) === mine) p.setAuthUrl(null);
        return result;
    };
    while (latest.get(p.blockId) === mine && !p.isCancelled() && Date.now() < deadlineMs) {
        try {
            const s = await RpcApi.AuthPollCommand(TabRpcClient, { sessionId });
            if (s.status === "success") return ended({ kind: "signed-in", email: s.email ?? null });
            // srv ends a sign-in left alone in its own words ("auth session timed out…"), which aren't for the person.
            if (s.status === "failed") return ended({ kind: "error", message: s.error.startsWith("auth session timed out") ? t("containerSignIn.timedOut") : s.error });
            if (s.status === "url-available" && link === undefined && !p.isCancelled()) {
                link = s.authUrl;
                // The person's time starts now, however long the container took.
                deadlineMs = Date.now() + SIGN_IN_LIMIT_MS;
                sessionsByUrl.set(link, sessionId);
                p.setAuthUrl(link);
                p.onWaiting(Date.now() + PERSON_LIMIT_MS);
                if ((await openOAuthBrowserPane(link, undefined)) === "failed") {
                    p.log("auth", "could not open a browser; copy the link from the box and open it", "warn");
                }
            }
        } catch (e) {
            // srv no longer has this sign-in (it restarted): the link on screen is dead.
            if (String((e as Error)?.message ?? e).includes("unknown session")) return ended({ kind: "error", message: t("containerSignIn.failed") });
            // Anything else may pass: keep polling.
        }
        await new Promise<void>((resolve) => setTimeout(resolve, POLL_MS));
    }
    // Cancelled, or given up on: this pane leaves the sign-in, which srv ends when no other pane waits for it.
    await RpcApi.AuthCancelCommand(TabRpcClient, { sessionId }).catch(() => {});
    return ended({ kind: "not-detected", stage: "inapp" });
}
