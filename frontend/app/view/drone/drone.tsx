// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Drone module barrel: its native pane tab manifest. Its code loads with the
// first Drone pane (drone-instance.tsx).

import { lazyPaneTab } from "@/app/block/lazy-pane-tab";
import { t } from "@/app/i18n/i18n";
import { sectionTitleOf } from "@/app/store/pane-sections";
import { DRONE_SECTIONS } from "./drone-sections";

/** Drone as a native pane tab (Pane Tab contract Phase 2c). */
export const dronePaneTab = lazyPaneTab({
    apiVersion: 1,
    view: "drone",
    // The Workflows feature was renamed to Drone
    // (SPEC_RENAME_WORKFLOWS_TO_DRONE_2026_05_18); persisted blocks still say
    // "workflows". The Jobs pane was folded into Drone's Jobs section
    // (SPEC_FOLD_JOBS_INTO_THE_DRONE_PANE_2026_12_18), so old "warden" panes
    // open this pane on its default Jobs section.
    aliases: ["workflows", "warden"],
    get label() { return t("deeplinks.views.drone"); },
    title: (meta) => sectionTitleOf(DRONE_SECTIONS, "drone", meta),
    icon: "diagram-project",
    defaultColor: "blue",
    // The shared per-pane zoom scales its bar, controls and run panel, not the graph, which has its
    // own zoom (REPORT_PANE_ZOOM_COVERAGE_2026_10_22.md §3.4); 13 px is its text size.
    capabilities: { holdsDrafts: true, noPadding: true, paneZoom: { baseFontSize: 13 } },
    sections: DRONE_SECTIONS,
    members: ["liveTitle"],
    load: () => import("./drone-instance"),
});
