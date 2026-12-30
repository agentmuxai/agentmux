// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How the AgentMux Cloud session reads in the UI, from `muxbus.status`. Pure
 * and dependency-free so every surface (host popover, instance panel, Connectors
 * → Accounts) agrees, and tests can use it without mocking the controller.
 */

/** The parts of `muxbus.status` these helpers read. */
interface MuxBusSessionFields {
    connected: boolean;
    valid: boolean;
    needsReauth?: boolean;
}

/**
 * The stored sign-in can't work anymore (its refresh was refused, or the
 * cloud moved to another sign-in client), so the UI offers "Sign in again".
 * docs/specs/SPEC_CLOUD_SETTINGS_DISCOVERY_2026_09_27.md §3.3, §3.5.
 */
export function muxbusNeedsSignInAgain(s: MuxBusSessionFields | null | undefined): boolean {
    return !!s?.needsReauth;
}

/** How long before the sign-in ends it is "about to end": the notice appears, and Connectors offers to sign in again. */
const ENDING_AHEAD_MS = 3 * 24 * 60 * 60 * 1000;

/** Still signed in, and only for a few days more. One that already ended has its own "sign in" state. */
export function muxbusSignInEndingSoon(
    s: { connected: boolean; needsReauth?: boolean; signInEndsAt?: number } | null | undefined,
    now: number
): boolean {
    if (!s?.connected || s.needsReauth || !s.signInEndsAt) return false;
    const left = s.signInEndsAt * 1000 - now;
    return left > 0 && left <= ENDING_AHEAD_MS;
}

/** Signed in, unexpired, and not a sign-in the cloud has left behind. */
export function isMuxBusSessionOk(s: MuxBusSessionFields | null | undefined): boolean {
    return !!s && s.connected && s.valid && !s.needsReauth;
}

/**
 * The session is on its way up: a sign-in is running (`signingIn`, the controller's `loading`), srv says delivery is
 * reconnecting (`deliveryState`, `muxbus:status`'s `delivery.state`), or the stored sign-in is good and the link is
 * not up yet. Not when signed out, nor when only a new sign-in helps, nor when it is plainly connected.
 */
export function isMuxBusConnecting(
    s: MuxBusSessionFields | null | undefined,
    signingIn: boolean,
    deliveryState?: string | null
): boolean {
    // A person signing in again is a connection under way, whatever the old sign-in was.
    if (signingIn) return true;
    if (s?.needsReauth) return false;
    return deliveryState === "reconnecting" || (!!s && s.valid && !s.connected);
}
