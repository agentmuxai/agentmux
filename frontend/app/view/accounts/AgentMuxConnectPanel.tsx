// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * AgentMux Cloud connect — the single, shared implementation of the AgentMux
 * Cloud sign-in (Cognito hosted-UI PKCE). Backed by the `muxbus.login /
 * .status / .disconnect` RPCs and the singleton credential store
 * (`db_muxbus_credentials`, one global row). AgentMux Cloud is one app-wide
 * session — NOT a pluralizable IdentityAccount — so it never goes through the
 * generic service-OAuth path (`oauth_client.rs` / `account.oauth.*`).
 *
 * `AgentMuxConnectPanel` is AgentMux Cloud's connect section in Connectors.
 *
 * Connectors' list shows the signed-in session as AgentMux Cloud's card; that
 * card (`connectors/connector-entries.ts`) reads the same controller
 * (`useMuxBusStatus`) so connect/disconnect refresh the card and the panel
 * together.
 *
 * See docs/specs/archive/SPEC_TRUST_CENTER_2026_06_15.md and muxbus/pkce.rs.
 */

import { createSignal, getOwner, onCleanup, Show, type Accessor, type JSX } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { ProviderLogo } from "@/element/ProviderLogo";
import { CopyableErrorMessage } from "@/app/errors/CopyableErrorMessage";
import { createMuxBusCloudConfig } from "./muxbus-cloud-config";
import { muxbusNeedsSignInAgain } from "./muxbus-session";
import { OTHER_GATEWAY_STATE } from "./muxbus-gateway";
import { CloseButton } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";
import type { MuxBusDisconnectResp } from "@/types/rpc/MuxBusDisconnectResp";
import type { MuxBusGatewayStatus } from "@/types/rpc/MuxBusGatewayStatus";
import { acceptMuxbusDelivery, onMuxbusStatusEvent, type MuxBusDeliveryStatus } from "@/store/muxbus-delivery";
import { MuxBusSignInChoices, type MuxBusIdentityProvider } from "./muxbus-sign-in-choices";
import { MuxBusSignOutButton } from "./muxbus-sign-out";
import { signInThroughThePage, signsInThroughTheAddress, signsInThroughThePage } from "./muxbus-page-sign-in";
import { MuxBusCodeEntry } from "./muxbus-code-entry";
import { CopyButton } from "@/app/element/copybutton";
import { getApi } from "@/util/app-api";
import { accountSignInOffered } from "@/app/store/server-caps";

// The build's fallback sign-in pair (.env.production), used together or not at all: a build without a client id has
// no domain of its own either, and signs in with what AgentMux Cloud publishes.
const MUXBUS_COGNITO_DOMAIN = (import.meta.env.VITE_MUXBUS_COGNITO_DOMAIN as string | undefined) ?? "";
const MUXBUS_CLIENT_ID =
    (import.meta.env.VITE_MUXBUS_CLIENT_ID as string | undefined) ?? "";

// One per app: the build's pair, else the one srv discovered, and the sign-ins
// the cloud publishes. Shared by every controller below.
const cloudConfig = createMuxBusCloudConfig(
    { cognitoDomain: MUXBUS_COGNITO_DOMAIN, clientId: MUXBUS_CLIENT_ID },
    () => RpcApi.MuxBusCloudConfigCommand(TabRpcClient),
);

interface MuxBusStatus {
    connected: boolean;
    email: string;
    cognitoDomain: string;
    expiresAt: number;
    valid: boolean;
    /** Only a new sign-in helps — see `muxbusNeedsSignInAgain`. */
    needsReauth: boolean;
    /** Whether cloud messages reach the agents (`@/store/muxbus-delivery`). */
    delivery?: MuxBusDeliveryStatus;
    /** Which AgentMux Cloud gateway srv uses and what is pending (`cloud:gateway`). */
    gateway?: MuxBusGatewayStatus;
    /** `other_gateway` when this channel is signed out because its cloud state belongs to another gateway; `loginError` says why. */
    loginState?: string;
    loginError?: string;
}

const DISCONNECTED: MuxBusStatus = {
    connected: false,
    email: "",
    cognitoDomain: "",
    expiresAt: 0,
    valid: false,
    needsReauth: false,
};

/**
 * Shared reactive controller for the AgentMux Cloud session. One instance is
 * the single source of truth for any UI that needs connection state — pass the
 * same controller to the gallery tile, the read-only row, and the connect
 * panel so a connect/disconnect updates all of them.
 */
export interface MuxBusController {
    status: Accessor<MuxBusStatus | null>;
    loading: Accessor<boolean>;
    /** True only while a sign-in (`connect`) is in flight: `loading` is also set by a sign-out. */
    signingIn: Accessor<boolean>;
    error: Accessor<string | null>;
    /** Re-pull `muxbus.status`. Treats any error as "disconnected". */
    refresh: () => Promise<void>;
    /**
     * Run the browser PKCE login (blocks up to 5 min), then refresh. With a
     * provider the browser goes straight to it; without, Cognito's own page.
     */
    connect: (identityProvider?: MuxBusIdentityProvider) => Promise<void>;
    /**
     * Abort an in-flight connect() — e.g. the user closed the login browser
     * tab and doesn't want to wait out the 5-min server-side timeout. Safe
     * to call even if nothing is in flight (no-op). Does not itself flip
     * `loading` — the pending connect() call resolves on its own once the
     * server-side abort lands, via its normal error path.
     */
    cancel: () => Promise<void>;
    /** Clear stored credentials, then refresh. */
    disconnect: () => Promise<void>;
    /**
     * True when this build has a compiled client id, or srv discovered one
     * from the cloud (`muxbus.cloudconfig`). Reactive: a build without one
     * turns true once `refresh()` has learned it.
     */
    isConfigured: () => boolean;
    /** The social sign-ins the cloud publishes, for `MuxBusSignInChoices`. */
    identityProviders: Accessor<string[]>;
    /** While a page-run sign-in waits (a browser signed in to a Headless server): the sign-in page's address, to open again or
     *  to open on another computer. Null otherwise. */
    signInUrl: Accessor<string | null>;
    /** True while a sign-in waits for the person to paste the code its page shows. */
    codeWanted: Accessor<boolean>;
    /** Give the waiting sign-in the pasted code; false when it wasn't taken (`error` says why). */
    submitCode: (code: string) => Promise<boolean>;
    /** True while a sign-in waits for the browser to come back to this computer, and could be done with a code instead. */
    canUseCodeInstead: () => boolean;
    /** Start the waiting sign-in again, with a code to paste: for a browser that can't reach this computer. */
    useCodeInstead: () => Promise<void>;
}

// One sign-in waits at a time, in srv, so every surface shows the same field for its code. Only the newest attempt may say how
// it ended: starting another replaces the one before it.
const [codeWanted, setCodeWanted] = createSignal(false);
let newestAttempt = 0;

// Every live controller's refresh. Several surfaces own a controller (the
// status bar's MuxBus dot, the version panel, Accounts); a sign-in or sign-out
// through one refreshes the rest at once, not on their own timers.
const liveRefreshers = new Set<() => Promise<void>>();

function refreshOthers(self: () => Promise<void>): void {
    for (const refresh of liveRefreshers) if (refresh !== self) void refresh();
}

/** What a sign-in run by the page does to the controller that asked for it. */
interface PageSignInEffects {
    signedIn: () => Promise<void>;
    fail: (message: string) => void;
    /** Why the system browser did not open the address (shown with the address), or null once it is not an issue. */
    reason: (message: string | null) => void;
    address: (url: string | null) => void;
}

// A browser signed in to a Headless server: the server has no window to open the sign-in page in, so the page opens it here.
async function connectThroughThePage(request: Parameters<typeof RpcApi.MuxBusLoginBeginCommand>[1], effects: PageSignInEffects) {
    try {
        const end = await signInThroughThePage(
            {
                // A start that failed in the page (the call itself) may have begun a flow in the server: end it.
                begin: () =>
                    RpcApi.MuxBusLoginBeginCommand(TabRpcClient, request).catch(async (e) => {
                        await RpcApi.MuxBusLoginCancelCommand(TabRpcClient).catch(() => {});
                        throw e;
                    }),
                status: () => RpcApi.MuxBusStatusCommand(TabRpcClient),
                open: (url) => openWhereThePersonIs(url, effects.reason),
                sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
                now: () => Date.now(),
            },
            (url) => effects.address(url)
        );
        if (end.kind === "signed-in") await effects.signedIn();
        else if (end.kind === "failed") effects.fail(end.error);
        else if (end.kind === "timeout") effects.fail(t("signin.timedOut"));
    } finally {
        effects.address(null);
    }
}

/** Opens a page of the sign-in service where the person is. A failure to open leaves the address for them to open. */
async function openWhereThePersonIs(url: string, reason: (why: string) => void): Promise<boolean> {
    if (!signsInThroughThePage()) {
        // The desktop: through the host, which says how the launcher ended.
        try {
            await getApi().openExternalChecked(url);
            return true;
        } catch (e) {
            reason(String((e as Error)?.message ?? e));
            return false;
        }
    }
    const opened = window.open(url, "_blank");
    if (opened) opened.opener = null;
    return opened !== null;
}

/**
 * What is left once this computer is signed out: the browser's own session, ended on the sign-out page, and a revoke that
 * failed. Returns what to tell the person, or null when there is nothing to tell.
 */
async function afterSignOut(ended: MuxBusDisconnectResp): Promise<string | null> {
    const said: string[] = [];
    if (ended.notRevoked) said.push(t("signin.signOut.notRevoked", { why: ended.notRevoked }));
    if (ended.signOutUrl && !(await openWhereThePersonIs(ended.signOutUrl, () => {}))) {
        said.push(t("signin.signOut.openPage", { url: ended.signOutUrl }));
    }
    return said.length > 0 ? said.join(" ") : null;
}

/** Abort an in-flight sign-in. Best effort: the pending connect() call still resolves (worst case via its own 5-min server-side timeout). */
async function cancelMuxBusLogin(): Promise<void> {
    try {
        await RpcApi.MuxBusLoginCancelCommand(TabRpcClient);
    } catch {
        // see above
    }
}

/** One sign-in or sign-out sends a few events in a row: they are one refresh. */
const FOLLOW_SETTLE_MS = 150;

/**
 * Ask again whenever srv says the delivery state changed, and when this window gets the focus. Each window is its own
 * runtime, so a sign-in in another window reaches this one as that event, and a window that was in the background
 * may have missed it; without this the status bar's dot waited for its minute poll or for the panel to open.
 */
function followTheSession(refresh: () => Promise<void>): void {
    let timer: number | undefined;
    const soon = () => {
        if (timer !== undefined) return;
        timer = window.setTimeout(() => {
            timer = undefined;
            void refresh();
        }, FOLLOW_SETTLE_MS);
    };
    const stopEvent = onMuxbusStatusEvent(soon);
    window.addEventListener("focus", soon);
    onCleanup(() => {
        stopEvent();
        window.removeEventListener("focus", soon);
        window.clearTimeout(timer);
    });
}

/** What a sign-in started from one surface writes to that surface, and reads of it. */
interface SignInSurface {
    signingIn: Accessor<boolean>;
    setError: (message: string | null) => void;
    setLoading: (loading: boolean) => void;
    setSigningIn: (signingIn: boolean) => void;
    setSignInUrl: (url: string | null) => void;
    refresh: () => Promise<void>;
}

/** The sign-in part of a controller: start one (in the browser here, or with a code to carry back), and give it that code. */
function createSignIn(surface: SignInSurface): Pick<MuxBusController, "connect" | "codeWanted" | "submitCode" | "canUseCodeInstead" | "useCodeInstead"> {
    let lastProvider: MuxBusIdentityProvider | undefined;
    let lastAttemptHere = 0;

    const connect = async (identityProvider?: MuxBusIdentityProvider, withCode = false) => {
        const attempt = ++newestAttempt;
        lastAttemptHere = attempt;
        const newest = () => attempt === newestAttempt;
        lastProvider = identityProvider;
        setCodeWanted(false);
        await cloudConfig.load();
        const signIn = cloudConfig.signIn();
        if (!signIn) {
            surface.setError("AgentMux client ID not configured (contact AgentMux team).");
            return;
        }
        surface.setError(null);
        surface.setLoading(true);
        surface.setSigningIn(true);
        // A browser signed in to a Headless server may be on another computer, so it is given a code to carry back.
        const pasteCode = withCode || signsInThroughThePage();
        const base = identityProvider ? { ...signIn, identityProvider } : signIn;
        const request = pasteCode ? { ...base, pasteCode } : base;
        const signedIn = async () => {
            await surface.refresh();
            refreshOthers(surface.refresh);
        };
        const fail = (message: string | null) => {
            if (newest()) surface.setError(message);
        };
        try {
            if (pasteCode || signsInThroughTheAddress()) {
                return await connectThroughThePage(request, {
                    signedIn: async () => { fail(null); await signedIn(); },
                    fail,
                    reason: fail,
                    address: (url) => {
                        if (!newest()) return;
                        surface.setSignInUrl(url);
                        setCodeWanted(url !== null && pasteCode);
                    },
                });
            }
            const result = await RpcApi.MuxBusLoginCommand(TabRpcClient, request);
            if (!newest()) return;
            // A user-initiated Cancel is not a failure — don't surface it as a scary error banner, just quietly go back to
            // "Not connected" (see cancel() and pkce.rs's per-attempt CANCELLED_IDS tracking, which is what produces this
            // exact error string).
            if (result.success) await signedIn();
            else if (result.error !== "sign-in cancelled") surface.setError(result.error ?? "Login failed.");
        } catch (e) {
            fail(String(e));
        } finally {
            // A newer attempt from this surface is still waiting; one from another surface leaves this one done.
            if (newest() || lastAttemptHere === attempt) {
                surface.setLoading(false);
                surface.setSigningIn(false);
            }
        }
    };

    const submitCode = async (code: string) => {
        try {
            const taken = await RpcApi.MuxBusLoginCodeCommand(TabRpcClient, { code });
            surface.setError(taken.accepted ? null : (taken.error ?? t("signin.code.refused")));
            return taken.accepted;
        } catch (e) {
            surface.setError(String(e));
            return false;
        }
    };

    return {
        connect,
        codeWanted,
        submitCode,
        canUseCodeInstead: () => surface.signingIn() && !codeWanted() && !signsInThroughThePage(),
        useCodeInstead: () => connect(lastProvider, true),
    };
}

export function useMuxBusStatus(): MuxBusController {
    const [status, setStatus] = createSignal<MuxBusStatus | null>(null);
    const [loading, setLoading] = createSignal(false);
    const [signingIn, setSigningIn] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [signInUrl, setSignInUrl] = createSignal<string | null>(null);

    // Only the latest refresh may set the status: an older one still in flight
    // (the status bar's 60 s poll, say) would otherwise land after a sign-in's
    // refresh and put back the state from before it.
    let refreshSeq = 0;
    const refresh = async () => {
        const seq = ++refreshSeq;
        // Not awaited: the status never waits on the cloud settings. A no-op
        // once srv has served the cloud's document.
        void cloudConfig.load();
        let next: MuxBusStatus;
        try {
            next = await RpcApi.MuxBusStatusCommand(TabRpcClient);
        } catch {
            // no credentials or server not reachable — treat as disconnected
            next = { ...DISCONNECTED };
        }
        if (seq === refreshSeq) {
            setStatus(next);
            if (next.delivery) acceptMuxbusDelivery(next.delivery);
        }
    };
    liveRefreshers.add(refresh);
    if (getOwner()) {
        onCleanup(() => liveRefreshers.delete(refresh));
        followTheSession(refresh);
    }

    const signIn = createSignIn({ signingIn, setError, setLoading, setSigningIn, setSignInUrl, refresh });

    const disconnect = async () => {
        setError(null);
        setLoading(true);
        try {
            // Longer than the usual wait: srv revokes the sign-in at the sign-in service before it answers (two, on a channel
            // that belonged to another gateway). The same as `agentmux account sign-out` waits.
            const ended = await RpcApi.MuxBusDisconnectCommand(TabRpcClient, { timeout: 45_000 });
            await refresh();
            refreshOthers(refresh);
            setError(await afterSignOut(ended));
        } catch (e) {
            setError(String(e));
        } finally {
            setLoading(false);
        }
    };

    const isConfigured = () => cloudConfig.signIn() !== null;

    return {
        status,
        loading,
        signingIn,
        error,
        refresh,
        cancel: cancelMuxBusLogin,
        disconnect,
        isConfigured,
        identityProviders: cloudConfig.identityProviders,
        signInUrl,
        ...signIn,
    };
}

// CopyableErrorMessage moved to frontend/app/errors/CopyableErrorMessage.tsx
// and exported (SPEC_ERROR_COPY_EVERYWHERE_2026_09_24.md §3, §5) so any
// surface can use it, not just this one — imported above.

/**
 * Connectors → Accounts gallery connect panel. Renders in the existing
 * accounts-chooser modal shell (no new SCSS). Uses the controller owned by
 * `AccountsManager` so the tile/row/panel stay in sync.
 */
function AgentMuxConnectPanel(props: {
    muxbus: MuxBusController;
    onClose: () => void;
}): JSX.Element {
    return (
        <div
            class="accounts-chooser-overlay"
            onClick={(e) => e.target === e.currentTarget && props.onClose()}
        >
            <div class="accounts-chooser" role="dialog" aria-label={t("agentmuxConnect.title")}>
                <div class="accounts-chooser-header">
                    <span class="account-tile-logo">
                        <ProviderLogo provider="agentmux" size={20} />
                    </span>
                    <span class="accounts-chooser-title">{t("agentmuxConnect.title")}</span>
                    <CloseButton label={t("agentmuxConnect.close")} tooltip={false} onClick={() => props.onClose()} />
                </div>
                <AgentMuxConnectBody muxbus={props.muxbus} />
            </div>
        </div>
    );
}

/** The sign-in itself, without a dialog around it: Connectors shows it in the section that opens
 *  under the AgentMux card or tile. */
export function AgentMuxConnectBody(props: { muxbus: MuxBusController }): JSX.Element {
    const { muxbus } = props;
    return (
        <div class="accounts-chooser-modes">
            <Show when={accountSignInOffered()} fallback={<div class="oauth-byo-note">{t("signin.workspaceProvided")}</div>}>
                <Show when={muxbus.error()}>
                    <CopyableErrorMessage class="identity-form-error" message={muxbus.error()!} />
                </Show>

            <Show
                when={muxbus.isConfigured()}
                fallback={
                    <div class="oauth-byo-note">
                        {t("agentmuxConnect.notConfigured")}
                    </div>
                }
            >
                <Show
                    when={muxbus.status()?.connected}
                    fallback={
                        <>
                            <div class="oauth-byo-note">{t("signin.panel.note")}</div>
                            <Show when={muxbus.status()?.loginState === OTHER_GATEWAY_STATE}>
                                <div class="oauth-byo-note">{muxbus.status()?.loginError}</div>
                                <div class="identity-key-actions">
                                    <MuxBusSignOutButton
                                        muxbus={muxbus}
                                        class="identity-btn identity-btn-secondary"
                                        label={t("signin.panel.disconnect")}
                                    />
                                </div>
                            </Show>
                            <Show when={muxbus.status()?.loginState !== OTHER_GATEWAY_STATE}>
                                <MuxBusSignInChoices
                                    identityProviders={muxbus.identityProviders()}
                                    loading={muxbus.loading()}
                                    label={t("signin.connectWithAgentMux")}
                                    cancelLabel={t("signin.connectingCancel")}
                                    onSignIn={(provider) => void muxbus.connect(provider)}
                                    onCancel={() => void muxbus.cancel()}
                                />
                                <MuxBusCodeEntry muxbus={muxbus} />
                                <Show when={muxbus.signInUrl()}>
                                    {(url) => (
                                        <div class="oauth-byo-note">
                                            <a href={url()} target="_blank" rel="noopener noreferrer">
                                                {t("signin.openPage")}
                                            </a>
                                            <CopyButton
                                                title={t("signin.copyLink")}
                                                onClick={async () => {
                                                    await getApi().writeClipboardText(url());
                                                }}
                                            />
                                        </div>
                                    )}
                                </Show>
                            </Show>
                        </>
                    }
                >
                    <div class="oauth-byo-note">
                        <Show
                            when={muxbusNeedsSignInAgain(muxbus.status())}
                            fallback={
                                <>
                                    <Rich k="signin.panel.connectedAs" params={{ who: muxbus.status()!.email || "AgentMux Cloud" }} />
                                    <Show when={!muxbus.status()!.valid}>{t("signin.panel.tokenExpired")}</Show>
                                </>
                            }
                        >
                            <Rich k="signin.panel.signInNoLongerWorks" params={{ who: muxbus.status()!.email || "AgentMux Cloud" }} />
                        </Show>
                    </div>
                    <Show when={muxbusNeedsSignInAgain(muxbus.status())}>
                        <MuxBusSignInChoices
                            identityProviders={muxbus.identityProviders()}
                            loading={muxbus.loading()}
                            label={t("signin.signInAgain")}
                            cancelLabel={t("signin.connectingCancel")}
                            onSignIn={(provider) => void muxbus.connect(provider)}
                            onCancel={() => void muxbus.cancel()}
                        />
                        <MuxBusCodeEntry muxbus={muxbus} />
                    </Show>
                    <div class="identity-key-actions">
                        <MuxBusSignOutButton
                            muxbus={muxbus}
                            class="identity-btn identity-btn-secondary"
                            label={t("signin.panel.disconnect")}
                        />
                    </div>
                </Show>
            </Show>
            </Show>
        </div>
    );
}

AgentMuxConnectPanel.displayName = "AgentMuxConnectPanel";
