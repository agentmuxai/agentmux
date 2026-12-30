// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Atlas module barrel: its native pane tab manifest. Its code loads with the first Atlas pane (atlas-instance.tsx).
import { lazyPaneTab } from "@/app/block/lazy-pane-tab";
import { t } from "@/app/i18n/i18n";

/** Atlas as a native pane tab: the Swarm's agents as a map (docs/specs/SPEC_ATLAS_AGENT_MAP_2026_11_13.md). */
export const atlasPaneTab = lazyPaneTab({
    apiVersion: 1,
    view: "atlas",
    get label() { return t("deeplinks.views.atlas"); },
    title: () => t("deeplinks.views.atlas"),
    icon: "map",
    defaultColor: "red",
    // Applies `term:zoom` as CSS zoom; the map fills the pane edge to edge.
    // holdsDrafts: the broadcast box typed here stays while another tab of the pane shows.
    capabilities: { holdsDrafts: true, paneZoom: {}, noPadding: true },
    members: ["liveTitle"],
    load: () => import("./atlas-instance"),
});
