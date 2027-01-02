// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Connectors pane's manifest. Its sections and their code load with the
// first Connectors pane (connectors-instance.tsx).

import { lazyPaneTab } from "@/app/block/lazy-pane-tab";
import { sectionTitleOf } from "@/app/store/pane-sections";
import { CONNECTORS_SECTIONS, CONNECTORS_VIEW } from "@/app/store/section-panes";
import { t } from "@/app/i18n/i18n";

export const connectorsPaneTab = lazyPaneTab({
    apiVersion: 1,
    view: CONNECTORS_VIEW,
    get label() { return t("connectors.title"); },
    title: (meta) => sectionTitleOf(CONNECTORS_SECTIONS, CONNECTORS_VIEW, meta, t("connectors.title")),
    icon: "plug",
    defaultColor: "green",
    // Applies `term:zoom` as CSS zoom.
    // holdsDrafts: a half-written MCP server form stays while another tab of the pane shows.
    capabilities: { holdsDrafts: true, paneZoom: {} },
    sections: CONNECTORS_SECTIONS,
    members: ["liveTitle"],
    load: () => import("./connectors-instance"),
});
