// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Settings module barrel: the pane's native pane tab manifest. Its code loads
// with the first Settings pane (settings-instance.tsx).

import { lazyPaneTab } from "@/app/block/lazy-pane-tab";
import { sectionTitleOf } from "@/app/store/pane-sections";
import { t } from "@/app/i18n/i18n";
import { SETTINGS_SECTIONS } from "./settings-model";

/** The settings pane as a native pane tab (Pane Tab contract Phase 2c),
 *  titled with its open section. */
export const settingsPaneTab = lazyPaneTab({
    apiVersion: 1,
    view: "settings",
    get label() {
        return t("deeplinks.views.settings");
    },
    title: (meta) => sectionTitleOf(SETTINGS_SECTIONS, "settings", meta),
    icon: "cog",
    defaultColor: "red",
    // The shared per-pane zoom; 12 px is its text size. REPORT_PANE_ZOOM_COVERAGE_2026_10_22.md.
    // holdsDrafts: a half-written instruction set stays while another tab of the pane shows.
    capabilities: { holdsDrafts: true, paneZoom: { baseFontSize: 12 } },
    sections: SETTINGS_SECTIONS,
    members: ["liveTitle"],
    load: () => import("./settings-instance"),
});
