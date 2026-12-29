// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How a call ends that the connection to srv took with it when it closed. srv may have done what was asked, or not have
 * heard of it: only what may safely run twice is asked for again after this.
 */

/** `EC-` as the timeout's own error: the call did not get through, and srv refused nothing. */
export const CONNECTION_LOST = "EC-LOST: the connection to AgentMux closed before the answer came";

export function isConnectionLost(error: unknown): boolean {
    return String((error as Error)?.message ?? error).startsWith("EC-LOST");
}
