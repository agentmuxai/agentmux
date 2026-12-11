// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Tower toolbar's view tabs: which views this machine has.

import type { TabItem } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { TowerViewModel } from "./tower-model";
import type { TowerView as TowerViewKind } from "./tower-util";

type ViewTab = TabItem<TowerViewKind>;

/** A tab whose words are looked up when read, so they follow the app's language. */
const tab = (id: TowerViewKind, icon: string, labelKey: string, tooltipKey: string): ViewTab => ({
    id,
    get label() {
        return t(labelKey);
    },
    icon,
    get tooltip() {
        return t(tooltipKey);
    },
});

const MEMORY = tab("memory", "memory", "tower.view.memory", "towerTabs.memoryTip");
const AGENTS = tab("agents", "robot", "towerTabs.agents", "towerTabs.agentsTip");
const PROCESSES = tab("processes", "server", "tower.view.tableAria", "towerTabs.processesTip");
const PANES = tab("panes", "table-columns", "tower.panes.aria", "towerTabs.panesTip");
const TOKENS = tab("tokens", "coins", "tower.tokens.tab", "towerTabs.tokensTip");

export function towerViewTabs(m: TowerViewModel): ViewTab[] {
    if (!m.hasTasks()) return [{ ...PROCESSES, tooltip: t("towerTabs.processesThereTip") }];
    // Memory and Panes are this computer's AgentMux only (SPEC_TOWER_PANES_VIEW_2026_10_21.md §6.4).
    return m.remote() ? [AGENTS, PROCESSES] : [MEMORY, AGENTS, PROCESSES, PANES, TOKENS];
}
