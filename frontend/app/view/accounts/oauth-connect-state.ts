// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The state of an OAuth connect (OAuthConnectPanel.tsx): the client, the flow's session and status,
// the polling, Connect, Reconnect's auto-start, Replace and Cancel. The pieces are made in the order the
// panel always made them: the order effects and the clean-up are registered in is part of what it does.

import { createEffect, createMemo, createSignal, on, onCleanup, untrack } from "solid-js";

import { RpcApi, type OAuthFlowStatus } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { openLink } from "@/app/store/global";
import type { AccountProvider } from "@/app/view/identity/identity-model";
import { PROVIDER_LABELS, refreshAccountCache } from "@/app/view/identity/identity-model";
import type { AccountOAuthClientInfo } from "@/types/rpc/AccountOAuthClientInfo";
import { muxbusDelivery, muxbusOffersSignIn } from "@/store/muxbus-delivery";
import { githubNeedsCloudSignIn, isNeedsCloudSignInError } from "./github-cloud-gate";
import { isBlockedError, setOAuthNote } from "./oauth-account-state";
import type { OAuthServiceInfo } from "./oauth-catalog";
import { clientUnavailable, createOAuthClientState } from "./OAuthClientSection";

const POLL_INTERVAL_MS = 2000;

/** What a finished connect reports. */
export interface OAuthConnectResult {
    accountId: string;
    /** Scopes asked for and unticked on the consent screen. */
    missingScopes: string[];
    email?: string | null;
}

export interface OAuthConnectPanelProps {
    provider: AccountProvider;
    /** Reactive account name from the parent form; optional when the sign-in names the account. */
    name?: () => string;
    /** Authorize this existing account again (Reconnect) instead of creating one. */
    accountId?: string;
    /** Scopes beyond the provider's base ones. */
    scopes?: string[];
    /** The address the provider's account picker starts on (a new connection for one already connected). */
    loginHint?: string;
    /** Start once the client is known, without a Connect click (a Reconnect). */
    autoStart?: boolean;
    /** Prefills the client id if the user has to enter the client again. */
    clientIdHint?: string;
    /** Connect with AgentMux's own client, whatever client the person saved (the GitHub App choice). */
    useBuiltinClient?: boolean;
    /** Called as a sign-in starts running, and as it stops: cancelled, failed, succeeded or unmounted. */
    onRunning?: (running: boolean) => void;
    /** Called once the backend reports success (account already created or updated). */
    onConnected: (result: OAuthConnectResult) => void;
    /** Shows a Cancel button beside Connect. */
    onCancel?: () => void;
}

const cancelSession = (sid: string) => void RpcApi.AccountOAuthCancelCommand(TabRpcClient, { sessionId: sid });

/** The connect whose Start srv has not answered yet. The panel makes its id, so Cancel can name a session before srv has. */
function createPendingStart(onCancel: (sid: string) => void) {
    let starting: string | null = null;
    return {
        /** A new Start: answers the id it asks srv to use. */
        open: (): string => {
            starting = `oauth-${crypto.randomUUID()}`;
            return starting;
        },
        /** Whether `id` is still the connect the panel is waiting on: false once it was cancelled or left. */
        waitingFor: (id: string): boolean => starting === id,
        /** Whether a connect's Start is out right now. */
        startingAny: (): boolean => starting !== null,
        /** srv answered the Start that was out. */
        answered: () => {
            starting = null;
        },
        /** Ends a connect srv has not answered yet: srv is told at once, and the answer is dropped when it comes. */
        cancel: () => {
            const sid = starting;
            if (sid === null) return;
            starting = null;
            onCancel(sid);
        },
    };
}

/** How often a panel that is gone asks again about a sign-in srv was past cancelling. */
const LEFT_POLLS = 10;

/**
 * Ends the sign-in of a panel that is gone. srv announces the account before the sign-in reads as done, so the change
 * can remove the panel first: where it is too late to cancel, what the provider left out is still recorded.
 */
async function leaveSession(sid: string): Promise<void> {
    try {
        const { cancelled } = await RpcApi.AccountOAuthCancelCommand(TabRpcClient, { sessionId: sid });
        // Cancelled or already over: one look says which. Refused: srv is writing the account, so its end is waited for.
        for (let looks = cancelled === false ? LEFT_POLLS : 1; looks > 0; looks--) {
            const s = await RpcApi.AccountOAuthPollCommand(TabRpcClient, { sessionId: sid });
            if (s.status === "success") return setOAuthNote(s.accountId, { missingScopes: s.missingScopes ?? [] });
            if (!stillRunning(s)) return;
            await new Promise((again) => window.setTimeout(again, POLL_INTERVAL_MS));
        }
    } catch {
        // srv is gone, or no longer knows the session: there is nothing to record.
    }
}

/** A status with more to come: srv is still waiting on the browser or the provider. */
const stillRunning = (s: OAuthFlowStatus | null): boolean =>
    s != null && s.status !== "success" && s.status !== "failed" && s.status !== "confirm-user";

/** The flow's session, its status, and the polling that follows it to its end. */
function createFlowSession(props: OAuthConnectPanelProps) {
    const [sessionId, setSessionId] = createSignal<string | null>(null);
    const [status, setStatus] = createSignal<OAuthFlowStatus | null>(null);
    const [busy, setBusy] = createSignal(false);
    const [localError, setLocalError] = createSignal<string | null>(null);

    let pollTimer: number | undefined;
    const pending = createPendingStart((sid) => {
        setBusy(false);
        cancelSession(sid);
    });
    let opened = false; // guard so we auto-open the auth URL only once
    let stopped = false;

    const stopPolling = () => {
        stopped = true;
        if (pollTimer !== undefined) {
            clearTimeout(pollTimer);
            pollTimer = undefined;
        }
    };

    const isRunning = () => stillRunning(status());

    onCleanup(() => {
        stopPolling();
        pending.cancel();
        const sid = sessionId();
        // Best-effort: release the backend session if we leave mid-flow.
        if (sid && isRunning()) void leaveSession(sid);
    });

    const finishSuccess = async (s: Extract<OAuthFlowStatus, { status: "success" }>) => {
        const missingScopes = s.missingScopes ?? [];
        await refreshAccountCache();
        props.onConnected({ accountId: s.accountId, missingScopes, email: s.email });
    };

    const applyStatus = (s: OAuthFlowStatus, sid: string) => {
        // What was left out is recorded before the status says success: the panel may be gone as soon as it does.
        if (s.status === "success") setOAuthNote(s.accountId, { missingScopes: s.missingScopes ?? [] });
        setStatus(s);
        if (s.status === "url-available" && !opened && !stopped) {
            opened = true;
            // The start reply holds an empty address until the flow has built the real one. srv opens the
            // browser for that flow itself, so it counts as opened and only the empty address is left out.
            if (s.authUrl) openLink(s.authUrl);
        }
        if (s.status === "success") {
            stopPolling();
            void finishSuccess(s);
            return;
        }
        if (s.status === "confirm-user") {
            stopPolling();
            return;
        }
        if (s.status === "failed") {
            stopPolling();
            // A reconnect its organization blocks shows on the account's card.
            if (props.accountId && isBlockedError(s.error)) setOAuthNote(props.accountId, { blocked: s.error });
            return;
        }
        // pending / url-available / code-emitted — keep polling. `poll` is a
        // hoisted function declaration (below) so this forward reference is safe.
        pollTimer = window.setTimeout(() => void poll(sid), POLL_INTERVAL_MS);
    };

    async function poll(sid: string) {
        if (stopped) return;
        try {
            const s = await RpcApi.AccountOAuthPollCommand(TabRpcClient, { sessionId: sid });
            // Cancelled or left while srv was answering: the answer is dropped.
            if (stopped || sid !== sessionId()) return;
            applyStatus(s, sid);
        } catch (e) {
            if (stopped || sid !== sessionId()) return;
            setStatus({ status: "failed", error: (e as Error)?.message ?? String(e) });
            stopPolling();
        }
    }

    return {
        sessionId, setSessionId, status, setStatus, busy, setBusy, localError, setLocalError,
        stopPolling, applyStatus, isRunning,
        cancelStarting: pending.cancel, waitingFor: pending.waitingFor, startingAny: pending.startingAny, answered: pending.answered,
        /** A new connect: the URL may open again, and polling may run. Answers the id it asks srv to use. */
        begin: (): string => {
            opened = false;
            stopped = false;
            return pending.open();
        },
        /** Back to the start: the URL may open again. */
        forgetOpened: () => {
            opened = false;
        },
    };
}

/** Nothing to connect with: AgentMux's own client is the one asked for and this build has none, or the provider hides its client and there is none. */
function connectUnavailable(info: OAuthServiceInfo, client: AccountOAuthClientInfo | null, builtinOnly: boolean): boolean {
    return builtinOnly ? client != null && !client.builtinAvailable : clientUnavailable(info, client);
}

/** Connect: asks srv to start the flow, and follows what it answers. */
function createConnect(
    props: OAuthConnectPanelProps,
    info: OAuthServiceInfo,
    client: ReturnType<typeof createOAuthClientState>,
    flow: ReturnType<typeof createFlowSession>,
) {
    const { setSessionId, setBusy, setLocalError, applyStatus } = flow;
    return async (opts?: { replaceGithubUser?: boolean }) => {
        const n = props.name?.().trim() ?? "";
        if (!n && !props.accountId && !info.namedBySignIn) {
            setLocalError("Enter a name first");
            return;
        }
        const picked = client.state.requestFields();
        if ("error" in picked) {
            setLocalError(picked.error);
            return;
        }
        setBusy(true);
        setLocalError(null);
        const asked = flow.begin();
        try {
            const scopes = props.scopes?.filter(Boolean) ?? [];
            const res = await RpcApi.AccountOAuthStartCommand(TabRpcClient, {
                provider: props.provider,
                name: props.accountId ? undefined : n || undefined,
                accountId: props.accountId,
                scopes: scopes.length > 0 ? scopes : undefined,
                replaceGithubUser: opts?.replaceGithubUser || undefined,
                loginHint: props.loginHint,
                sessionId: asked,
                ...picked.fields,
            });
            if (!flow.waitingFor(asked)) {
                // Cancelled while srv was starting it: whatever session it made is ended, and nothing opens.
                if (res.sessionId) cancelSession(res.sessionId);
                return;
            }
            flow.answered();
            // srv holds the secret now; the input doesn't need it any more.
            client.state.clearSecret();
            if (res.error || !res.sessionId || !res.status) {
                const error = res.error ?? "Could not start the OAuth flow";
                if (props.accountId && isBlockedError(error)) setOAuthNote(props.accountId, { blocked: error });
                setLocalError(error);
                return;
            }
            setSessionId(res.sessionId);
            applyStatus(res.status, res.sessionId);
        } catch (e) {
            if (!flow.waitingFor(asked)) return;
            flow.answered();
            setLocalError((e as Error)?.message ?? String(e));
        } finally {
            // A newer connect may be starting by now: its own answer ends the busy state.
            if (!flow.startingAny()) setBusy(false);
        }
    };
}

/** The OAuth connect's state: everything the panel's markup reads, and what it does. */
export function createOAuthConnect(props: OAuthConnectPanelProps, info: OAuthServiceInfo) {
    const client = createOAuthClientState(info, props.clientIdHint, props.useBuiltinClient === true);
    const flow = createFlowSession(props);
    const { sessionId, setSessionId, status, setStatus, localError, setLocalError, stopPolling } = flow;

    const connect = createConnect(props, info, client, flow);

    // From Connect until the attempt is over, however it ends: a parent may keep the panel only that long.
    const running = createMemo(() => flow.busy() || flow.isRunning());
    createEffect(on(running, (now) => props.onRunning?.(now), { defer: true }));
    onCleanup(() => {
        if (untrack(running)) props.onRunning?.(false);
    });

    // GitHub through AgentMux's own App needs the Cloud sign-in: say so, with the sign-in, in place of Connect.
    const needsCloud = () =>
        githubNeedsCloudSignIn(
            props.provider,
            client.state.loaded() &&
                !client.state.showFields() &&
                (props.useBuiltinClient === true || client.state.info()?.saved !== true),
            muxbusDelivery(),
        );

    const unavailable = () => connectUnavailable(info, client.state.info(), props.useBuiltinClient === true);

    // A Reconnect starts by itself once it knows it has a client to use, and, for GitHub, a Cloud sign-in.
    let autoStarted = false;
    createEffect(() => {
        if (!props.autoStart || autoStarted || !client.state.loaded() || client.state.showFields() || needsCloud() || unavailable()) return;
        autoStarted = true;
        void connect();
    });

    // The person agreed to replace the GitHub user this account is connected as.
    const replaceUser = () => {
        stopPolling();
        setSessionId(null);
        setStatus(null);
        void connect({ replaceGithubUser: true });
    };

    const reset = () => {
        stopPolling();
        flow.cancelStarting();
        const sid = sessionId();
        if (sid) cancelSession(sid);
        setSessionId(null);
        setStatus(null);
        setLocalError(null);
        flow.forgetOpened();
    };

    // The person signed in from the prompt: the answer that sent them there no longer holds.
    createEffect(
        on(muxbusDelivery, (delivery) => {
            if (delivery == null || muxbusOffersSignIn(delivery)) return;
            if (isNeedsCloudSignInError(localError())) setLocalError(null);
            const s = status();
            if (s?.status === "failed" && isNeedsCloudSignInError(s.error)) setStatus(null);
        }),
    );

    const label = PROVIDER_LABELS[props.provider] ?? props.provider;

    return { client, status, localError, busy: flow.busy, needsCloud, unavailable, connect, replaceUser, reset, label };
}

/** What the panel's markup reads. */
export type OAuthConnectState = ReturnType<typeof createOAuthConnect>;
