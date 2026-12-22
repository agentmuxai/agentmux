// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The sort the person last chose in the agent picker, kept on this machine. Split out of AgentPicker.tsx (#13044 S6).

import { getSettingPref, setSettingPref } from "@/app/store/ui-pref";
import { DEFAULT_AGENT_SORT, type AgentSortOption } from "./AgentPickerFilterBar";

/** Kept in the `agentpicker:sortby` setting, so it is the same in every window and browser and survives an upgrade.
 *  The key below is where an older version kept it in the browser; it is read once if the setting has none. */
const AGENT_SORT_STORAGE_KEY = "agentPicker:sortBy";

/** What an older version kept in the browser. */
const legacySort = (): string | undefined => localStorage.getItem(AGENT_SORT_STORAGE_KEY) ?? undefined;

export function loadStoredSort(): AgentSortOption {
    const raw = getSettingPref("agentpicker:sortby", legacySort);
    return raw === "recent" || raw === "name" || raw === "type" ? raw : DEFAULT_AGENT_SORT;
}

export function storeSort(sort: AgentSortOption): void {
    setSettingPref("agentpicker:sortby", sort);
}
