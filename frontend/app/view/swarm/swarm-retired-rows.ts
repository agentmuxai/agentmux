// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { settingsAtom } from "@/app/store/global";
import { getSettingPref, setSettingPref } from "@/app/store/ui-pref";

// Retired-row persistence (SPEC_SWARM_DISPATCH_ATTRIBUTION_AND_LIFECYCLE_2026_08_19.md §3.3).
//
// `_retiredRowKeys` was in-memory only, so a dismissed dead-session row came back on every reload,
// a direct contributor to the "48 rows for a couple of real calls" symptom that spec root-causes.
// It is now persisted in the `swarm:retiredrows` setting, so a dismissal also survives an upgrade and
// is the same in every browser. The browser key below is where an older version kept it; it is read
// once if the setting has none.

const RETIRED_ROW_KEYS_STORAGE_KEY = "agentmux:swarm-retired-rows";

/** What an older version kept in the browser, until the setting has a list. */
function legacyRetiredRows(): [string, number][] | undefined {
    const raw = localStorage.getItem(RETIRED_ROW_KEYS_STORAGE_KEY);
    return raw ? (JSON.parse(raw) as [string, number][]) : undefined;
}

export function loadRetiredRowKeysFromStorage(): Map<string, number> {
    // A list saved under the setting's Fleet name is read before the older browser key, which then isn't carried over.
    const newer = (settingsAtom() as Record<string, unknown> | null | undefined)?.["fleet:retiredrows"];
    const stored: unknown = getSettingPref("swarm:retiredrows", newer === undefined ? legacyRetiredRows : () => undefined) ?? newer;
    if (!Array.isArray(stored)) return new Map();
    return new Map(stored.filter((e): e is [string, number] => Array.isArray(e) && typeof e[0] === "string" && typeof e[1] === "number"));
}

export function saveRetiredRowKeysToStorage(retired: Map<string, number>): void {
    setSettingPref("swarm:retiredrows", Array.from(retired.entries()));
}
