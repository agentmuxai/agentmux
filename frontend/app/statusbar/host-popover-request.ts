// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A way for another view (the Swarm) to ask the status bar's network panel to open: pairing happens there, and the Swarm only points at
 * it. The pill (HostPopover.tsx) is the one place that opens it; it watches the count and opens when the count goes up.
 * Spec: docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md section 8.
 */

import { createEffect, createSignal, on } from "solid-js";

const [openRequests, setOpenRequests] = createSignal(0);

/** How many times something has asked for the network panel; the pill opens it when this goes up. */
export const hostPopoverOpenRequests = openRequests;

/** Ask the status bar to open the network panel. Nothing happens where the pill is not shown. */
export function requestHostPopover(): void {
    setOpenRequests((n) => n + 1);
}

/** Run `open` each time something asks for the network panel (not for the count it starts at); a request opens the panel and never closes it. Call once, under the pill. */
export function onHostPopoverRequest(open: () => void): void {
    createEffect(on(openRequests, open, { defer: true }));
}
