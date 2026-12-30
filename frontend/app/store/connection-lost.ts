// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How a call ends that the connection to srv took with it when it closed. srv may have done what was asked, or not have
 * heard of it: only what may safely run twice is asked for again after this.
 */

/** The call did not get through, and srv refused nothing. Plain words, since many places show a message as it came:
 *  whatever needs to tell this apart asks `isConnectionLost`. */
export const CONNECTION_LOST = "The connection to AgentMux closed before the answer came";

export function isConnectionLost(error: unknown): boolean {
    return String((error as Error)?.message ?? error).startsWith(CONNECTION_LOST);
}
