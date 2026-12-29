// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pop-up used this key. Stopping it, not only its default, is what keeps the composer under the pop-up from
 * acting on the same press: Escape there stops the agent, and the arrows and Enter recall and send.
 */
export function consumeKey(e: KeyboardEvent): void {
    e.preventDefault();
    e.stopPropagation();
}
