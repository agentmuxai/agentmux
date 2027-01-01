// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Factory module barrel: its native pane tab manifest. Its code loads with the first Factory pane
// (factory-instance.tsx).

import { lazyPaneTab } from "@/app/block/lazy-pane-tab";
import { t } from "@/app/i18n/i18n";

import { FACTORY_SECTIONS } from "./factory-sections";

/** The Factory as a native pane tab: the whole factory as one read-only live graph (SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §4). */
export const factoryPaneTab = lazyPaneTab({
    apiVersion: 1,
    view: "factory",
    get label() { return t("deeplinks.views.factory"); },
    title: () => t("deeplinks.views.factory"),
    icon: "custom@factory",
    defaultColor: "red",
    // Applies `term:zoom` as CSS zoom; the graph fills the pane edge to edge.
    capabilities: { paneZoom: {}, noPadding: true },
    sections: FACTORY_SECTIONS,
    // Its pane tab has no members: the graph is the view, and the title is its label.
    members: [],
    load: () => import("./factory-instance"),
});
