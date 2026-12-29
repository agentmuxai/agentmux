// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { placeText } from "@/app/deeplinks/place-markup";
import { plainSettingText } from "./settings-markup";
import { createEffect, createSignal, on } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { sectionKeyOf, sectionOf, type PaneSections } from "@/app/store/pane-sections";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { ownLabelKey } from "@/app/store/system-words";
import { getPlatform } from "@/util/platformutil";
import { readZoom } from "@/app/store/zoom-factor";

export type SettingsSection =
    | "appearance"
    | "animations"
    | "window"
    | "browser"
    | "terminal"
    | "keyboard"
    | "sounds"
    | "notifications"
    | "recording"
    | "devices"
    | "widgets"
    | "agents"
    | "supervisor"
    | "kanban"
    | "advanced";

/** One searchable settings row. `keywords` is where "synonyms match" lives —
 *  see docs/specs/SPEC_SETTINGS_PANE_SEARCH_2026_09_21.md §3.4. Declared
 *  once per row, colocated in each section file (named-key objects, e.g.
 *  `APPEARANCE_SETTINGS.theme`), and referenced by the row's own
 *  `<SettingRow>` JSX for `label`/`description` — one string, not a
 *  duplicate copy — so the index can never drift from what's on screen. */
export interface SettingsIndexEntry {
    id: string;
    label: string;
    description?: string;
    section: SettingsSection;
    /** The heading the row sits under inside its section ("Tool-call tones"), when it sits under one:
     *  the middle of the result's path, "Sounds › Tool-call tones › Volume". */
    group?: string;
    keywords: string[];
    /** An entry whose settings live in another pane: choosing it runs this instead of showing a row. */
    opens?: () => void;
    /** A developer option: the row, and so the search result, exist only while dev mode is on. */
    devOnly?: boolean;
    /** Absent: everywhere. A row that does nothing on this system is left out of its section and both searches. */
    when?: () => boolean;
}

/** Whether a setting's row is there on this system (`when`). */
export function shownHere(entry: Pick<SettingsIndexEntry, "when">): boolean {
    return entry.when?.() ?? true;
}

/** What a registry names about a row: the dictionary keys of its label, its description and the heading it sits
 *  under, and the rest as `SettingsIndexEntry` has it. */
interface SettingEntrySpec {
    id: string;
    section: SettingsSection;
    /** A function where the words differ by system (system-words.ts): the key to use now. So for the two below. */
    labelKey: string | (() => string);
    descriptionKey?: string | (() => string);
    groupKey?: string | (() => string);
    keywords: string[];
    opens?: () => void;
    devOnly?: boolean;
    when?: () => boolean;
}

/** Each setting's description key, by the setting's id: SettingRow draws a description's place links from it. */
export const DESCRIPTION_KEYS = new Map<string, () => string>();

/**
 * A `SettingsIndexEntry` whose label, description and group are read from the dictionary each time they are read,
 * so a row and a search result follow the language: both are read inside the view, where a language change re-runs
 * them. The keywords stay as written (English synonyms and the setting's own key), so a search by either still finds it.
 */
export function settingEntry(spec: SettingEntrySpec): SettingsIndexEntry {
    const { labelKey, descriptionKey, groupKey, ...rest } = spec;
    const keyNow = typeof descriptionKey === "string" ? () => descriptionKey : descriptionKey;
    if (keyNow) DESCRIPTION_KEYS.set(spec.id, keyNow);
    return {
        ...rest,
        get label() {
            return t(typeof labelKey === "string" ? labelKey : labelKey());
        },
        get description() {
            // A place in it is its words here, for the search; the row draws it as a link (SettingRow).
            return keyNow ? plainSettingText(placeText(keyNow())) : undefined;
        },
        get group() {
            return groupKey ? t(typeof groupKey === "string" ? groupKey : groupKey()) : undefined;
        },
    };
}

// Label text only, hoisted here so viewName can read it without importing
// from settings-view.tsx, which would reintroduce the circular import
// settings.tsx exists to avoid. settings-view.tsx's RAIL references this
// too, so the two can never drift out of sync.
export const SETTINGS_SECTION_LABELS: Record<SettingsSection, string> = {
    get appearance() {
        return t("settings.sections.appearance");
    },
    get animations() {
        return t("settings.sections.animations");
    },
    get window() {
        return t("settings.sections.window");
    },
    get browser() {
        return t("settings.sections.browser");
    },
    get terminal() {
        return t("settings.sections.terminal");
    },
    get keyboard() {
        return t("settings.sections.keyboard");
    },
    get sounds() {
        return t("settings.sections.sounds");
    },
    get notifications() {
        return t(ownLabelKey(getPlatform(), "settings.sections.notifications"));
    },
    get recording() {
        return t("settings.sections.recording");
    },
    get devices() {
        return t("settings.sections.devices");
    },
    get widgets() {
        return t("settings.sections.widgets");
    },
    get agents() {
        return t("settings.sections.agents");
    },
    get supervisor() {
        return t("settings.sections.supervisor");
    },
    get kanban() {
        return t("settings.sections.kanban");
    },
    get advanced() {
        return t("settings.sections.advanced");
    },
};

/** Where a setting sits in the pane, outermost first, ending in its own name:
 *  ["Sounds", "Tool-call tones", "Volume"]. Two settings with the same name are told apart by this.
 *  Here (not only in settings-index) so the command palette can label its settings
 *  entries without importing every section's component graph. */
export function settingsPath(e: Pick<SettingsIndexEntry, "section" | "group" | "label">): string[] {
    const section = SETTINGS_SECTION_LABELS[e.section];
    const path = [section];
    if (e.group && e.group !== section && e.group !== e.label) path.push(e.group);
    path.push(e.label);
    return path;
}

/** Settings' sections, in rail order, as its manifest declares them (pane-sections.ts). */
export const SETTINGS_SECTIONS: PaneSections<SettingsSection> = {
    default: "appearance",
    items: [
        { id: "appearance", get label() { return SETTINGS_SECTION_LABELS.appearance; }, icon: "palette" },
        { id: "animations", get label() { return SETTINGS_SECTION_LABELS.animations; }, icon: "wand-magic-sparkles" },
        { id: "window", get label() { return SETTINGS_SECTION_LABELS.window; }, icon: "table-cells" },
        { id: "browser", get label() { return SETTINGS_SECTION_LABELS.browser; }, icon: "globe" },
        { id: "terminal", get label() { return SETTINGS_SECTION_LABELS.terminal; }, icon: "terminal" },
        { id: "keyboard", get label() { return SETTINGS_SECTION_LABELS.keyboard; }, icon: "keyboard" },
        { id: "sounds", get label() { return SETTINGS_SECTION_LABELS.sounds; }, icon: "volume-high" },
        { id: "notifications", get label() { return SETTINGS_SECTION_LABELS.notifications; }, icon: "bell" },
        { id: "recording", get label() { return SETTINGS_SECTION_LABELS.recording; }, icon: "microphone" },
        { id: "devices", get label() { return SETTINGS_SECTION_LABELS.devices; }, icon: "mobile-screen" },
        { id: "widgets", get label() { return SETTINGS_SECTION_LABELS.widgets; }, icon: "puzzle-piece" },
        { id: "agents", get label() { return SETTINGS_SECTION_LABELS.agents; }, icon: "robot" },
        { id: "supervisor", get label() { return SETTINGS_SECTION_LABELS.supervisor; }, icon: "user-shield" },
        { id: "kanban", get label() { return SETTINGS_SECTION_LABELS.kanban; }, icon: "table-columns" },
        { id: "advanced", get label() { return SETTINGS_SECTION_LABELS.advanced; }, icon: "sliders" },
    ],
};

/** The settings pane's state behind its native pane tab (`settingsPaneTab`,
 *  settings.tsx): the open section and the search query. */
export class SettingsViewModel {
    activeSection: () => SettingsSection;
    setSection: (s: SettingsSection) => void;
    viewName: () => string;
    /** The pane's zoom (`term:zoom`), applied to the whole view; 1 without a block (tests). */
    zoom: () => number;
    /** The board the Kanban section was asked to show (`settings:kanban-board`, a slug), from the cog on a Kanban pane. */
    kanbanBoard: () => string | null;
    /** Which click of the cog asked (`settings:kanban-ask`): a second click on the same board is a new ask. */
    kanbanAsk: () => number;
    /** A setting row a link asked for (`settings:reveal`, its id) and which ask it was (`settings:reveal-ask`). */
    /** A link's setting row to reveal; `focus` when the person's own click asked for it (G13). */
    revealRequest: () => { id: string; ask: number; focus: boolean } | null;
    /** Clears the ask once the row is shown, so a remount does not show it again. */
    clearReveal: () => void;

    // Search query — docs/specs/SPEC_SETTINGS_PANE_SEARCH_2026_09_21.md §3.5.
    // Same plain-createSignal treatment as activeSection (no blockAtom; see
    // that field's own comment below for why) — it's transient UI state, not
    // something that needs to persist across a pane reload.
    query: () => string;
    setQuery: (q: string) => void;

    /** `block`: the pane's meta, which holds the open section under `settings:section` like every
     *  sectioned pane's, so Browser's Manage profiles… or a widget-bar entry can open it on one, an
     *  open Settings follows when asked for another, and the section survives a remount. Without it
     *  (tests), the section is local state. */
    constructor(block?: Pick<PaneTabHostContext, "meta" | "setMeta"> & { blockId?: string }) {
        if (block) {
            // Shown at once, then saved: a search result in another section looks for its row
            // right after switching, before the meta write comes back. A change from outside
            // (another entry point asking for a section) still lands through the meta.
            const fromMeta = () => sectionOf(SETTINGS_SECTIONS, "settings", block.meta());
            const [section, setLocal] = createSignal<SettingsSection>(fromMeta());
            createEffect(on(fromMeta, setLocal, { defer: true }));
            this.activeSection = section;
            this.setSection = (s) => {
                setLocal(s);
                void block.setMeta({ [sectionKeyOf("settings")]: s });
            };
        } else {
            const [section, setSection] = createSignal<SettingsSection>(SETTINGS_SECTIONS.default);
            this.activeSection = section;
            this.setSection = setSection;
        }
        this.viewName = () => SETTINGS_SECTION_LABELS[this.activeSection()];
        // Through the held level when the pane has an id, so `Zoom fit` can try a zoom here without a write.
        this.zoom = () => (block?.blockId ? paneZoom(block.blockId, block.meta()) : readZoom(block?.meta()));
        this.kanbanAsk = () => {
            const ask = block?.meta()?.["settings:kanban-ask"];
            return typeof ask === "number" ? ask : 0;
        };
        this.kanbanBoard = () => {
            const board = block?.meta()?.["settings:kanban-board"];
            return typeof board === "string" && board ? board : null;
        };
        this.revealRequest = () => {
            const id = block?.meta()?.["settings:reveal"];
            const ask = block?.meta()?.["settings:reveal-ask"];
            const focus = block?.meta()?.["deeplink:focus"] === true;
            return typeof id === "string" && id ? { id, ask: typeof ask === "number" ? ask : 0, focus } : null;
        };
        this.clearReveal = () => void block?.setMeta({ "settings:reveal": null, "settings:reveal-ask": null, "deeplink:focus": null });
        const [query, setQuery] = createSignal("");
        this.query = query;
        this.setQuery = setQuery;
    }
}
