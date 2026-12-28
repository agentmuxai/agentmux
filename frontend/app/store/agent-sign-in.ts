// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether an agent is signed in: the one answer the pane's header pill, its footer strip, the account
 * actions and the unavailable panel all read, so the pane cannot say "Signed out" above and "Logged in"
 * below.
 *
 * Only a real sign-in signal says "signed out": a pane's own live auth failure, srv's stored `auth`
 * failure on the block (`agent:last_failure`, the class a 401 or the harness's own auth-required
 * gets), or srv's `signed_out` runtime state, which is derived from that same record and from a launch
 * that stopped at sign-in. Another failure class (a quota, a refused feature, a busy provider) never
 * does. A turn in flight is evidence the agent can work, so it clears the stored signals (the live
 * failure of this very turn still counts). With none of them, the launch flow's own answer stands.
 */

import { unavailableOfMeta } from "./agent-unavailable";
import type { AgentRuntimeState } from "@/types/rpc/AgentRuntimeState";

export type SignInState = "authenticated" | "unauthenticated" | "unknown";

export interface SignInFacts {
    /** A turn is running now. */
    live: boolean;
    /** The pane holds a live auth failure it raised itself (a 401 on this pane's turn). */
    liveAuthFailure: boolean;
    /** The block's meta, where srv stores `agent:last_failure`. */
    meta: Record<string, unknown> | null | undefined;
    /** srv's runtime state for the agent, when the row is known. */
    runtimeState?: AgentRuntimeState;
    /** What the launch flow found: confirmed signed in, stopped at sign-in, or not checked yet. */
    launch: SignInState;
    now: number;
}

/**
 * Whether srv's runtime row leaves the pane's agent waiting for a sign-in: `signed_out`, or `stopped` (nothing registered,
 * no controller) in a pane whose launch stopped at sign-in, which is all the row can say of that one. The launch mark alone
 * is not enough: it can outlive the sign-in.
 */
export function waitsForSignIn(
    meta: Record<string, unknown> | null | undefined,
    runtimeState: AgentRuntimeState | undefined
): boolean {
    return runtimeState === "signed_out" || (runtimeState === "stopped" && meta?.["agent:launch_blocked"] === "sign_in");
}

export function signInStateOf(f: SignInFacts): SignInState {
    if (f.liveAuthFailure) return "unauthenticated";
    if (!f.live) {
        if (f.runtimeState === "signed_out") return "unauthenticated";
        if (unavailableOfMeta(f.meta, false, f.now)?.reason === "signed_out") return "unauthenticated";
    }
    return f.launch;
}
