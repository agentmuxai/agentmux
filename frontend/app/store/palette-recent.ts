// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The commands a person ran from the command palette, newest first (SPEC_COMMAND_PALETTE_TOP_CENTRE_2026_11_17.md §5,
// R29 to R33). The last 20, by command id, in the `palette:recent` setting: the same in every window and browser, and after a restart or an upgrade.
// A command run by a key, a menu or an agent is not here; the list is what the person picked in the palette.

import { t } from "@/app/i18n/i18n";
import type { CommandEntry } from "@/app/store/command-registry";
import { getSettingPref, setSettingPref } from "@/app/store/ui-pref";

/** How many are kept (R29). */
export const RECENT_KEPT = 20;

/** What an older version kept in the browser's local storage. */
function legacy(): string[] | undefined {
    const raw = localStorage.getItem("palette:recent");
    return raw === null ? undefined : (JSON.parse(raw) as string[]);
}

function recent(): string[] {
    const stored: unknown = getSettingPref("palette:recent", legacy);
    if (!Array.isArray(stored)) return [];
    return stored.filter((id): id is string => typeof id === "string").slice(0, RECENT_KEPT);
}

/** The remembered command ids, newest first. Reactive. */
export function recentCommandIds(): string[] {
    return recent();
}

/** `id` was run from the palette: it goes to the front, once, and the list keeps its 20 newest (R29). */
export function rememberCommand(id: string): void {
    setSettingPref("palette:recent", [id, ...recent().filter((r) => r !== id)].slice(0, RECENT_KEPT));
}

/** Forget every remembered command (R32). */
export function clearRecentCommands(): void {
    setSettingPref("palette:recent", []);
}

/** The palette command that empties the list (R32). Shown only while there is something to forget. */
export const clearRecentEntry: CommandEntry = {
    id: "palette:clearRecent",
    get label() { return t("cmd.window.clearRecent"); },
    category: "Window",
    icon: "clock-rotate-left",
    keywords: "recent history forget reset commands palette",
    when: () => recent().length > 0,
    execute: clearRecentCommands,
};
