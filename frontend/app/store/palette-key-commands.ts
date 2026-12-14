// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Palette entries for the commands the shortcut table binds to a key, so a person who cannot remember a
 * chord can still find the command by name. Each runs the code its key runs: a global command through the
 * dispatcher's handler, a pane's own command through the focused pane's runner (`window.__agentmux_shortcuts`).
 * The ids are the table's command ids, so the palette shows the key beside the name (`shortcutFor`).
 *
 * `KEY_COMMANDS` is the hand-written list of the global ones (a readable name, an icon, search words); the
 * pane-scoped rows (Files, Editor, Documents, Browser, Terminal) are derived from the table and show only
 * while a pane of that kind has focus. `KEY_COMMANDS_WITHOUT_ENTRY` lists, with its reason, every table
 * command that has no entry; `command-registry-coverage.test.ts` fails on a table row in neither place.
 */

import { t } from "@/app/i18n/i18n";
import { DEFAULT_KEYBINDINGS, type KeyBindingRow, type KeyPane } from "@/app/keybindings/defaults";
import { rowLabel } from "@/app/keybindings/labels";
import { DOC_TAB_HOSTS } from "@/app/keybindings/registry";
import { supportsBackdrop } from "@/app/backdrop/meta";
import { openBackdropMenu } from "@/app/backdrop/backdrop-menu";
import { getBlockComponentModel, getFocusedBlockId } from "@/app/store/block-component-registry";
import type { CommandEntry } from "@/app/store/command-registry";
import { devModeOn } from "@/app/store/dev-mode";
import { openInstructionSets } from "@/app/store/section-panes";

/** The view type of the focused pane, if one has focus. */
function focusedView(): string | undefined {
    try {
        const blockId = getFocusedBlockId();
        return blockId ? getBlockComponentModel(blockId)?.viewModel?.viewType : undefined;
    } catch {
        return undefined;
    }
}

interface KeyCommandSpec {
    id: string;
    labelKey: string;
    category: string;
    icon?: string;
    keywords?: string;
    /** Only while a pane of this view type has focus. */
    view?: string;
    /** Only in dev mode. */
    dev?: boolean;
}

export const KEY_COMMANDS: readonly KeyCommandSpec[] = [
    { id: "help:shortcuts", labelKey: "settings.sections.keyboard", category: "Help", icon: "keyboard", keywords: "keys hotkeys chords list sheet help" },
    { id: "pane:new", labelKey: "paletteKeys.paneNew", category: "Pane", icon: "plus", keywords: "add open pane launcher" },
    { id: "tab:rename", labelKey: "paletteKeys.tabRename", category: "Tab", icon: "pen", keywords: "name title tab" },
    { id: "tab:moveLeft", labelKey: "paletteKeys.tabMoveLeft", category: "Tab", icon: "arrow-left", keywords: "reorder tab" },
    { id: "tab:moveRight", labelKey: "paletteKeys.tabMoveRight", category: "Tab", icon: "arrow-right", keywords: "reorder tab" },
    { id: "tab:goto:last", labelKey: "paletteKeys.tabGotoLast", category: "Tab", icon: "arrow-right-to-bracket", keywords: "tab end" },
    { id: "pane:focus:next", labelKey: "paletteKeys.paneNext", category: "Pane", icon: "arrow-right", keywords: "focus cycle forward" },
    { id: "pane:focus:prev", labelKey: "paletteKeys.panePrev", category: "Pane", icon: "arrow-left", keywords: "focus cycle backward" },
    { id: "pane:swap:up", labelKey: "paletteKeys.swapUp", category: "Pane", icon: "arrow-up", keywords: "move exchange neighbour above" },
    { id: "pane:swap:down", labelKey: "paletteKeys.swapDown", category: "Pane", icon: "arrow-down", keywords: "move exchange neighbour below" },
    { id: "pane:swap:left", labelKey: "paletteKeys.swapLeft", category: "Pane", icon: "arrow-left", keywords: "move exchange neighbour" },
    { id: "pane:swap:right", labelKey: "paletteKeys.swapRight", category: "Pane", icon: "arrow-right", keywords: "move exchange neighbour" },
    { id: "pane:dock:left", labelKey: "paletteKeys.dockLeft", category: "Pane", icon: "arrow-left", keywords: "dock side column full height move edge" },
    { id: "pane:dock:right", labelKey: "paletteKeys.dockRight", category: "Pane", icon: "arrow-right", keywords: "dock side column full height move edge" },
    { id: "pane:resize:up", labelKey: "paletteKeys.borderUp", category: "Pane", icon: "arrows-up-down", keywords: "resize taller shorter" },
    { id: "pane:resize:down", labelKey: "paletteKeys.borderDown", category: "Pane", icon: "arrows-up-down", keywords: "resize taller shorter" },
    { id: "pane:resize:left", labelKey: "paletteKeys.borderLeft", category: "Pane", icon: "arrows-left-right", keywords: "resize wider narrower" },
    { id: "pane:resize:right", labelKey: "paletteKeys.borderRight", category: "Pane", icon: "arrows-left-right", keywords: "resize wider narrower" },
    { id: "pane:refocus", labelKey: "paletteKeys.refocus", category: "Pane", icon: "crosshairs", keywords: "focus keyboard caret" },
    { id: "pane:replaceWithLauncher", labelKey: "paletteKeys.replaceWithShortcuts", category: "Pane", icon: "table-cells-large", keywords: "launcher empty pane replace" },
    { id: "pane:changeConnection", labelKey: "paletteKeys.changeConnection", category: "Pane", icon: "plug", keywords: "ssh remote wsl host connection" },
    { id: "pane:find", labelKey: "paletteKeys.find", category: "Pane", icon: "magnifying-glass", keywords: "search text" },
    { id: "pane:voice", labelKey: "paletteKeys.voice", category: "Pane", icon: "microphone", keywords: "dictate speak talk" },
    { id: "term:multiInput", labelKey: "paletteKeys.multiInput", category: "Pane", icon: "keyboard", keywords: "broadcast multi input terminals" },
    { id: "view:zoom:resetAll", labelKey: "paletteKeys.zoomResetAll", category: "View", icon: "magnifying-glass", keywords: "actual size zoom every pane" },
    { id: "agent:focusComposer", labelKey: "paletteKeys.focusComposer", category: "Agent", icon: "pen-to-square", keywords: "composer input type", view: "agent" },
    { id: "dev:perfHud", labelKey: "keys.dev.perfHud", category: "Dev", icon: "gauge", keywords: "fps frames perf overlay", dev: true },
    { id: "dev:diagnostics", labelKey: "paletteKeys.diagnostics", category: "Dev", icon: "stethoscope", keywords: "diagnostics dispatch keys debug", dev: true },
];

/** Table commands with no palette entry, each with the reason. A row in neither list fails the coverage test. */
export const KEY_COMMANDS_WITHOUT_ENTRY: Readonly<Record<string, string>> = {
    "app:escape": "Escape closes whatever is open; it is a key, not an action to run by name",
    ...Object.fromEntries(
        [1, 2, 3, 4, 5, 6, 7, 8].map((n) => [`tab:goto:${n}`, "numbered; Next Tab, Previous Tab and Go to Last Tab cover them"])
    ),
    ...Object.fromEntries(
        [1, 2, 3, 4, 5, 6, 7, 8, 9].map((n) => [`pane:focus:${n}`, "numbered; Focus Pane Up, Down, Left, Right and Next Pane cover them"])
    ),
};

/** Run a table command as its key would: the dispatcher's handler for a global one. */
async function runGlobal(command: string): Promise<void> {
    const { keyCommands } = await import("@/app/store/keymodel-dispatch");
    keyCommands.get(command)?.({ type: "keydown", key: "", code: "", repeat: false } as MuxKeyboardEvent);
}

/** Run a pane's own table command in the focused pane (its runner, as for MuxAPI's RunCommand). */
async function runInFocusedPane(command: string): Promise<void> {
    const api = (window as unknown as { __agentmux_shortcuts?: { run: (c: string) => unknown } }).__agentmux_shortcuts;
    await api?.run(command);
}

function specEntry(spec: KeyCommandSpec): CommandEntry {
    const entry: CommandEntry = {
        id: spec.id,
        get label() { return t(spec.labelKey); },
        category: spec.category,
        icon: spec.icon,
        keywords: spec.keywords,
        execute: () => runGlobal(spec.id),
    };
    if (spec.dev) entry.when = devModeOn;
    if (spec.view) entry.when = () => focusedView() === spec.view;
    return entry;
}

const PANE_CATEGORY: Record<KeyPane, string> = { browser: "Browser", doctabs: "Documents", editor: "Editor", files: "Files" };

/** Whether the focused pane is one a table row of this kind reaches. */
function paneHasFocus(pane: KeyPane | "term"): boolean {
    const view = focusedView();
    if (!view) return false;
    return pane === "doctabs" ? DOC_TAB_HOSTS.includes(view) : pane === "term" ? view === "term" : view === pane;
}

/** The pane-scoped rows (and the terminal's own), once per command, shown while their pane has focus. */
function paneRowEntries(): CommandEntry[] {
    const seen = new Set<string>(KEY_COMMANDS.map((s) => s.id));
    const out: CommandEntry[] = [];
    for (const row of DEFAULT_KEYBINDINGS) {
        const pane: KeyPane | "term" | undefined = row.pane ?? (row.command.startsWith("term:") ? "term" : undefined);
        if (!pane || seen.has(row.command)) continue;
        seen.add(row.command);
        out.push(paneRowEntry(row, pane));
    }
    return out;
}

function paneRowEntry(row: KeyBindingRow, pane: KeyPane | "term"): CommandEntry {
    const category = pane === "term" ? "Terminal" : PANE_CATEGORY[pane];
    return {
        id: row.command,
        get label() { return rowLabel(row); },
        category,
        get keywords() { return `${category} ${rowLabel(row)}`; },
        when: () => paneHasFocus(pane),
        execute: () => runInFocusedPane(row.command),
    };
}

/** Backdrop… and Instruction sets: entries the pane menu and the Settings pane had alone. */
function placeEntries(): CommandEntry[] {
    return [
        {
            id: "pane:backdrop",
            get label() { return t("cmd.pane.backdrop"); },
            category: "Pane",
            icon: "fill-drip",
            keywords: "background colour color image theme pane backdrop",
            when: () => supportsBackdrop(focusedView()),
            execute: () => openBackdropMenu(getFocusedBlockId()),
        },
        {
            id: "open:bundles",
            get label() { return t("cmd.open.bundles"); },
            category: "Open",
            icon: "box-archive",
            keywords: "instruction sets bundle bundles agents import export abf agentmux file",
            execute: () => void openInstructionSets(),
        },
    ];
}

/** Every entry this file adds: the global key commands, the pane-scoped rows, Backdrop… and Instruction sets. */
export function keyCommandEntries(): CommandEntry[] {
    return [...KEY_COMMANDS.map(specEntry), ...paneRowEntries(), ...placeEntries()];
}
