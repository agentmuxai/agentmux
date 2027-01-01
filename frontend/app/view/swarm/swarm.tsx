// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Swarm module barrel: its native pane tab manifest. Its code loads with the
// first Swarm pane (swarm-instance.tsx).

import { lazyPaneTab } from "@/app/block/lazy-pane-tab";
import { SWARM_SECTIONS, SWARM_TITLE } from "./swarm-section";


/** Swarm as a native pane tab (Pane Tab contract Phase 2c). */
export const swarmPaneTab = lazyPaneTab({
    apiVersion: 1,
    view: "swarm",
    // The name the pane is being renamed to opens it already (a saved pane, a widget entry, a panes.open call).
    aliases: ["fleet"],
    label: "Fleet",
    title: () => SWARM_TITLE,
    icon: "diagram-project",
    defaultColor: "red",
    // Applies `term:zoom` as CSS zoom; fills the pane edge to edge.
    capabilities: { holdsDrafts: true, paneZoom: {}, noPadding: true },
    sections: SWARM_SECTIONS,
    members: ["liveTitle", "search"],
    load: () => import("./swarm-instance"),
});
