// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The highlight that runs along the border of a status-bar indicator while it is still connecting: the LAN diamond
 * while LAN is on and has found no peer, the AgentMux Cloud dot while it signs in or reconnects. Drawn by
 * StatusBar.scss (`.status-connecting-ring`) as a turning gradient behind a border-only mask, so only `transform`
 * moves; with the motion policy reducing `status` it is a still ring. Decoration only: the indicator's own tooltip
 * and aria-label say what is going on.
 */

import type { JSX } from "solid-js";

export function ConnectingRing(props: { shape: "diamond" | "dot" }): JSX.Element {
    return <span class="status-connecting-ring" classList={{ "status-connecting-ring--dot": props.shape === "dot" }} aria-hidden="true" />;
}
