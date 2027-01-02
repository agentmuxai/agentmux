// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Mind pane's manifest (its view id stays "memory"). Its sections and their code load with the
// first Memory pane (memory-instance.tsx).

import { lazyPaneTab } from "@/app/block/lazy-pane-tab";
import { sectionTitleOf } from "@/app/store/pane-sections";
import { MEMORY_SECTIONS, MEMORY_VIEW } from "@/app/store/section-panes";
import { t } from "@/app/i18n/i18n";

export const memoryPaneTab = lazyPaneTab({
    apiVersion: 1,
    view: MEMORY_VIEW,
    get label() {
        return t("deeplinks.views.memory");
    },
    title: (meta) => sectionTitleOf(MEMORY_SECTIONS, MEMORY_VIEW, meta, t("deeplinks.views.memory")),
    icon: "brain",
    defaultColor: "jade",
    // Applies `term:zoom` as CSS zoom.
    capabilities: { holdsDrafts: true, paneZoom: {} },
    sections: MEMORY_SECTIONS,
    members: ["liveTitle"],
    load: () => import("./memory-instance"),
});
