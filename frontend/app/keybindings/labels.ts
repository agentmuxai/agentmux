// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The words of the shortcut table. The table (defaults.ts) holds dictionary keys and imports nothing at run time,
// so the scripts that check it against a desktop's own shortcuts can load it with plain node. Everything that shows
// or reports a name reads it here. A command id, a category and a help group stay as written: code compares them.

import { t } from "@/app/i18n/i18n";
import english from "@/app/i18n/locales/en.json";
import { translate } from "@/app/i18n/translate";
import { DEFAULT_KEYBINDINGS, type KeyBindingRow, type KeyCategory } from "./defaults";
import type { TipArea } from "./tips";

type Named = Pick<KeyBindingRow, "command" | "labelKey" | "labelArgs">;

/** A row's name in the app's language; a command the table doesn't have is shown by its id. Reactive. */
export function rowLabel(row: Named): string {
    return row.labelKey ? t(row.labelKey, row.labelArgs) : row.command;
}

/** A command's name in English whatever the app's language: what MuxAPI tells an agent. */
export function englishCommandLabel(command: string): string {
    const row = DEFAULT_KEYBINDINGS.find((r) => r.command === command);
    return row?.labelKey ? translate([{ locale: "en", dict: english }], row.labelKey, row.labelArgs) : command;
}

const CATEGORY_NAMES: Record<KeyCategory, () => string> = {
    "Tabs & windows": () => t("keys.category.tabsAndWindows"),
    Panes: () => t("keys.category.panes"),
    "Find & zoom": () => t("keys.category.findAndZoom"),
    Terminal: () => t("deeplinks.views.term"),
    Documents: () => t("keys.category.documents"),
    Editor: () => t("deeplinks.views.editor"),
    Files: () => t("deeplinks.views.files"),
    General: () => t("keys.category.general"),
};

/** A category's heading. Reactive. */
export function categoryName(category: KeyCategory): string {
    return CATEGORY_NAMES[category]?.() ?? category;
}

const AREA_NAMES: Record<TipArea, () => string> = {
    Panes: () => t("keys.category.panes"),
    Window: () => t("tips.area.window"),
    Tabs: () => t("tips.area.tabs"),
    Terminal: () => t("deeplinks.views.term"),
    Editor: () => t("deeplinks.views.editor"),
    Files: () => t("deeplinks.views.files"),
    Media: () => t("deeplinks.views.media"),
    Agent: () => t("deeplinks.views.agent"),
    Find: () => t("tips.area.find"),
    Browser: () => t("deeplinks.views.browser"),
    Memory: () => t("deeplinks.views.memory"),
    Atlas: () => t("deeplinks.views.atlas"),
    Drone: () => t("deeplinks.views.drone"),
};

/** The heading of an area of the Help tips (tips.ts). Reactive. */
export function areaName(area: TipArea): string {
    return AREA_NAMES[area]?.() ?? area;
}

/** The `helpGroup`s of the table: rows that show as one line. */
const GROUP_NAMES: Record<string, () => string> = {
    "Go to tab 1–8": () => t("keys.group.gotoTab"),
    "Split in a direction": () => t("keys.group.splitDirection"),
    "Focus pane by direction": () => t("keys.group.focusDirection"),
    "Focus pane 1–9": () => t("keys.group.focusNumber"),
    "Swap pane with neighbour": () => t("keys.group.swapPane"),
    "Dock pane to a side": () => t("keys.group.dockPane"),
    "Resize pane": () => t("keys.group.resizePane"),
};

/** A help group's line. Reactive. */
export function groupName(group: string): string {
    return GROUP_NAMES[group]?.() ?? group;
}
