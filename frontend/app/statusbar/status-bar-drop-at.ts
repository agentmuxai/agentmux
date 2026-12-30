// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { DropAt } from "./status-bar-fit";

/** Which fit tier hides each of AgentMux's items in a bar too narrow even for its rows (the rest stay: the backend dot,
 *  update and version notices). The bar wraps onto a second row, and a third, before any of these goes. Higher tiers
 *  hide more; before it goes, system-stats sheds its readouts in StatusBar.scss. */
export const DROP_AT: Record<string, DropAt | undefined> = {
    gpu: 2,
    "history-usage": 2,
    "token-usage": 2,
    // The first to go, at a tier of its own: it comes and goes on its own, so it never takes another readout with it.
    "last-sound": 0,
    "browser-pause-all": 3,
    // Kept longer than the readouts: while it shows, an agent is reading this instance and the person must be able to see and end it.
    "debug-attach": 3,
    // A count that asks for the person: kept longer than the readouts, shed before the network indicators.
    chat: 3,
    // Quiet unless a dream runs or a retirement counts down; while one counts down it is kept (slotDropAt), as a countdown has a veto.
    dreams: 3,
    "multi-input": 3,
    config: 3,
    host: 3,
    // One icon for each floating pane: past the readouts that matter more, before the network indicators go.
    floaters: 3,
    connectivity: 4,
    muxbus: 4,
    "system-stats": 4,
};
