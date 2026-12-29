// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The views the landing demo offers. Any other view opens as a plain "Not in the demo." card. */
export const DEMO_ALLOWED_VIEWS = new Set(["agent", "swarm", "kanban", "atlas", "drone", "memory", "editor", "term", "help"]);

/** The pane a split opens, to pick what goes in it. It is no widget, so it has no place in the bar. */
export const DEMO_PICKER_VIEWS = new Set(["shortcuts", "launcher"]);

export const DEMO_UNAVAILABLE_VIEW = "demo-unavailable";
export const DEMO_UNAVAILABLE_TEXT = "Not in the demo.";
export const DEMO_UNAVAILABLE_NOTE = "This pane is left out of the preview.";
