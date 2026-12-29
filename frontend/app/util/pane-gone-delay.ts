// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How long after a pane's view goes the window has heard from srv whether the pane went too. On its own, so a low-level
 * module that waits this long does not pull in the window's store with pane-in-window.ts.
 */
export const PANE_GONE_AFTER_MS = 5000;
