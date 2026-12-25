// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The palette's settings entries (SPEC_COMMAND_PALETTE_REACH_ANYTHING_2026_12_18
 * Phase 1): one per row of the Settings pane's own index, so the palette and the
 * pane's search bar read the same registry. The row's label is the setting's, its
 * detail is the path above it ("Sounds › Tool-call tones"), as the search bar
 * shows it. Choosing one opens Settings at its section with the row revealed —
 * the deep link's settings anchor, through the one executor — or runs the
 * entry's own `opens` when the setting lives in another pane. A `devOnly` entry
 * follows dev mode, as it does in the search bar. An entry whose section the
 * deep-link registry does not name cannot be opened by anchor, so it names no
 * entry.
 *
 * The index itself is loaded lazily (see {@link loadSettingsEntries}): importing
 * it statically would pull every settings section's component graph into the
 * palette's, and the palette must stay light and instant. The load starts when
 * this module is first imported — the palette's own module loads with the app —
 * so the entries are normally in place before the palette is ever opened, and
 * until they land the palette simply lists no settings. A failed load leaves it
 * that way rather than rejecting into the palette: the palette keeps working,
 * minus settings.
 */

import { createSignal } from "solid-js";
import { deepLinkView } from "@/app/deeplinks/registry";
import { devModeOn } from "@/app/store/dev-mode";
import type { CommandEntry } from "@/app/store/command-registry";
import { settingsPath, type SettingsIndexEntry } from "@/app/view/settings/settings-model";
import { shownHere } from "@/app/view/settings/settings-model";

/** The palette group these entries list under while browsing. */
export const SETTINGS_GROUP = "Settings";

/** The section ids the settings deep link accepts (the `section` place's enum), or empty when the view declares none. */
function linkableSections(): ReadonlySet<string> {
    const place = deepLinkView("settings")?.places.find((p) => p.id === "section");
    const varSeg = place?.segments.find((s) => typeof s !== "string" && s.var === "section");
    return new Set(varSeg && typeof varSeg !== "string" ? (varSeg.values ?? []).map((v) => v.id) : []);
}

/**
 * One palette entry per linkable setting in `index`. Label and detail read live
 * off the index entry, so a language change reaches them as it reaches the
 * Settings pane's own rows.
 */
export function settingsEntriesFrom(index: readonly SettingsIndexEntry[]): CommandEntry[] {
    const sections = linkableSections();
    return index.filter((entry) => sections.has(entry.section)).map((entry) => ({
        id: `setting:${entry.id}`,
        get label() {
            return entry.label;
        },
        category: SETTINGS_GROUP,
        icon: "cog",
        keywords: [...entry.keywords, entry.section, entry.id].join(" "),
        get detail() {
            return settingsPath(entry).slice(0, -1).join(" › ");
        },
        when: () => (!entry.devOnly || devModeOn()) && shownHere(entry),
        execute: async (opts) => {
            if (entry.opens) return entry.opens();
            const [{ openDestination }, { showRefusal }] = await Promise.all([
                import("@/app/deeplinks/open"),
                import("@/app/deeplinks/refusal-notice"),
            ]);
            const out = await openDestination(
                { view: "settings", place: "section", values: { section: entry.section }, anchor: entry.id },
                { source: { kind: "person", via: "palette" }, ...(opts?.forceNew ? { target: { kind: "new" as const } } : {}) },
            );
            showRefusal(out, entry.label);
        },
    }));
}

const [loaded, setLoaded] = createSignal<CommandEntry[]>([]);
let loading: Promise<void> | undefined;

/**
 * The settings entries loaded so far (none until the index has landed). Reactive:
 * a palette reading it rebuilds its list when the load lands — which, the load
 * starting at this module's import, is normally before the palette is opened.
 */
export function peekSettingsEntries(): CommandEntry[] {
    return loaded();
}

/** Loads the settings index once and builds the entries from it. Resolves at once once loaded or failed. */
export function loadSettingsEntries(): Promise<void> {
    loading ??= import("@/app/view/settings/settings-index")
        .then((m) => {
            setLoaded(settingsEntriesFrom(m.SETTINGS_INDEX));
        })
        .catch(() => {
            setLoaded([]);
        });
    return loading;
}

// Start the load with the module: the palette's module loads with the app, so the
// entries land before the palette is opened, off every keystroke's path.
void loadSettingsEntries();
