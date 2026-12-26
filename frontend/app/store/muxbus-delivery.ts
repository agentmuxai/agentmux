// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether cloud (MuxBus) messages are reaching this channel's agents, as srv
 * derives it (`muxbus::delivery_status`): `muxbus.status`'s `delivery`, kept
 * live by the `muxbus:status` event. One signal for every surface (the status
 * bar indicator, Settings), and the pure wording they share.
 */

import { createSignal } from "solid-js";

import type { MuxBusDeliveryStatus } from "@/types/rpc/MuxBusDeliveryStatus";

import { t } from "@/app/i18n/i18n";
import { WpsEvent } from "@/app/store/mps-events";
export type { MuxBusDeliveryStatus } from "@/types/rpc/MuxBusDeliveryStatus";

/** The `muxbus:status` WebSocket event. */
export const MUXBUS_STATUS_EVENT = WpsEvent.MuxbusStatus;

/**
 * How long "reconnecting" stays quiet before the status bar shows it: a
 * reconnect or token refresh that recovers sooner is not worth a glance.
 * srv tells the agents after the same time.
 */
export const RECONNECTING_QUIET_MS = 2 * 60 * 1000;

const [muxbusDelivery, setMuxbusDelivery] = createSignal<MuxBusDeliveryStatus | null>(null);

/** The latest delivery status, or null before srv has said. */
export { muxbusDelivery };

/** Take a status from `muxbus.status` or the event; ignores anything malformed. */
export function acceptMuxbusDelivery(next: unknown): void {
    const s = next as Partial<MuxBusDeliveryStatus> | null | undefined;
    if (
        s?.state !== "signed_out" &&
        s?.state !== "connected" &&
        s?.state !== "reconnecting" &&
        s?.state !== "needs_sign_in" &&
        s?.state !== "keyring_locked"
    ) {
        return;
    }
    if (typeof s.since_ms !== "number") return;
    setMuxbusDelivery(s as MuxBusDeliveryStatus);
}

const eventListeners = new Set<() => void>();

/**
 * Runs `listener` whenever srv says the delivery state changed (the `muxbus:status` event). The cloud session the
 * status bar's dot and Settings read (`muxbus.status`) is fetched, not sent with the event, so each window's
 * controller asks again here: another window's sign-in or sign-out reaches it as this event and nothing else.
 * Returns the unsubscribe.
 */
export function onMuxbusStatusEvent(listener: () => void): () => void {
    eventListeners.add(listener);
    return () => void eventListeners.delete(listener);
}

/** The `muxbus:status` event: take its status, then tell the listeners. */
export function acceptMuxbusEvent(next: unknown): void {
    acceptMuxbusDelivery(next);
    for (const listener of [...eventListeners]) listener();
}

/** `ms` as local `HH:MM`. */
export function clockTime(ms: number): string {
    return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
}

type MuxBusIndicatorTone = "warn" | "error";

interface MuxBusIndicator {
    tone: MuxBusIndicatorTone;
    label: string;
    tip: string;
    /** Clicking it starts the sign-in. */
    signIn: boolean;
    /** Clicking it asks the system to unlock the keyring. */
    unlock?: boolean;
}

/**
 * What the status bar shows, or null for nothing: connected is quiet, a
 * channel that isn't signed in shows nothing new, and reconnecting stays
 * quiet for its first {@link RECONNECTING_QUIET_MS}, and altogether while
 * `unreachableShown` (the Offline indicator already names MuxBus).
 */
export function muxbusIndicator(
    s: MuxBusDeliveryStatus | null | undefined,
    nowMs: number,
    unreachableShown = false
): MuxBusIndicator | null {
    if (!s) return null;
    switch (s.state) {
        case "needs_sign_in":
            return {
                tone: "error",
                label: t("muxbusDelivery.signInLabel"),
                tip: t("muxbusDelivery.signInTip", { time: clockTime(s.since_ms) }),
                signIn: true,
            };
        case "reconnecting":
            if (unreachableShown || nowMs - s.since_ms < RECONNECTING_QUIET_MS) return null;
            return {
                tone: "warn",
                label: t("muxbusDelivery.reconnectingLabel"),
                tip: t("muxbusDelivery.reconnectingTip", { time: clockTime(s.since_ms), error: errorNote(s.last_error) }),
                signIn: false,
            };
        case "keyring_locked":
            return {
                tone: "error",
                label: t("muxbusDelivery.keyringLabel"),
                tip: t("muxbusDelivery.keyringTip", { time: clockTime(s.since_ms) }),
                signIn: false,
                unlock: true,
            };
        case "connected":
            if (!s.keyring_locked) return null;
            return {
                tone: "warn",
                label: t("muxbusDelivery.keyringLabel"),
                tip: t("muxbusDelivery.keyringSoonTip"),
                signIn: false,
                unlock: true,
            };
        default:
            return null;
    }
}

/** " (why)" after a time, when srv says why; else nothing. */
const errorNote = (error: string | null | undefined): string => (error ? ` (${error})` : "");

/** The state in one line, for Settings. */
export function muxbusDeliveryLine(s: MuxBusDeliveryStatus | null | undefined): string {
    if (!s) return t("kanban.drawer.loading");
    const email = s.account_email;
    switch (s.state) {
        case "connected":
            if (s.keyring_locked) return t("muxbusDelivery.keyringLockedSoon");
            return email ? t("muxbusDelivery.connectedAs", { email }) : t("muxbusDelivery.connected");
        case "reconnecting":
            return t("muxbusDelivery.reconnecting", { time: clockTime(s.since_ms), error: errorNote(s.last_error) });
        case "needs_sign_in": {
            const time = clockTime(s.since_ms);
            return email ? t("muxbusDelivery.needsSignInAs", { time, email }) : t("muxbusDelivery.needsSignIn", { time });
        }
        case "keyring_locked":
            return t("muxbusDelivery.keyringLocked", { time: clockTime(s.since_ms) });
        case "signed_out":
            return t("muxbusDelivery.signedOut");
    }
}

/**
 * What Sign out should say before it deletes the sign-in, or null to go
 * ahead. While MuxBus, or only its sign-in server, can't be reached the
 * stored sign-in is fine and recovers by itself; signing out deletes it, and
 * signing in again needs both to be reachable. It also says signing out ends
 * every other window's sign-in on this channel: the stored sign-in is the
 * channel's, shared by all its processes. A locked keyring is asked about
 * too: the sign-in in it is only out of reach, and signing out deletes it.
 */
export function muxbusSignOutWarning(s: MuxBusDeliveryStatus | null | undefined): string | null {
    const alsoEndsOtherWindows = ` ${t("muxbusSignOut.alsoEndsOtherWindows")}`;
    if (muxbusOnlyLocked(s)) {
        return `${t("muxbusDelivery.signOutWhileLocked")}${alsoEndsOtherWindows}`;
    }
    if (s?.state === "reconnecting") {
        return `${t("muxbusDelivery.signOutWhileDown", { time: clockTime(s.since_ms) })}${alsoEndsOtherWindows}`;
    }
    if (s?.state === "connected" && s.sign_in_unreachable) {
        return `${t("muxbusDelivery.signOutWhileServerDown")}${alsoEndsOtherWindows}`;
    }
    return null;
}

/** Settings offers "Sign in" in these states, "Sign out" in the others. */
export function muxbusOffersSignIn(s: MuxBusDeliveryStatus | null | undefined): boolean {
    return !s || s.state === "signed_out" || s.state === "needs_sign_in";
}

/** The keyring that holds the sign-in is locked and no new sign-in is called for: Unlock is what helps. */
export function muxbusOnlyLocked(s: MuxBusDeliveryStatus | null | undefined): boolean {
    return !!s?.keyring_locked && !muxbusOffersSignIn(s);
}
