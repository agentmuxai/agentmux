// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The help pane's shortcut list, generated from the default table so it can't
// drift from what the keys do.

import { t } from "@/app/i18n/i18n";
import type { KeyCategory } from "./defaults";
import { formatKey, type KeyPlatform } from "./keys";
import { groupName, rowLabel } from "./labels";
import { bindingsView, effectiveRows } from "./registry";

export interface HelpEntry {
    label: string;
    keys: string[];
    /** The command, or the first of a group's commands: what Settings opens a row for. */
    command: string;
    /** The default keys, when the person changed them (a group shows none). */
    defaults?: string[];
    /** The person removed every key: Help says "Not set". */
    unbound?: boolean;
}

export interface HelpSection {
    category: KeyCategory;
    entries: HelpEntry[];
}

const CATEGORY_ORDER: KeyCategory[] = ["General", "Tabs & windows", "Panes", "Find & zoom", "Terminal", "Documents", "Editor", "Files"];

/** "Ctrl+1"…"Ctrl+8" → "Ctrl+1–8"; "Ctrl+Shift+↑"… → "Ctrl+Shift+↑/↓/←/→". */
function compactKeys(labels: string[]): string {
    if (labels.length < 2) return labels[0] ?? "";
    let prefix = labels[0];
    for (const l of labels) {
        while (!l.startsWith(prefix)) prefix = prefix.slice(0, -1);
    }
    const rest = labels.map((l) => l.slice(prefix.length));
    if (rest.some((r) => r === "")) return labels.join(", ");
    const nums = rest.map(Number);
    if (rest.every((r) => /^\d$/.test(r)) && nums.every((n, i) => i === 0 || n === nums[i - 1] + 1)) {
        return `${prefix}${rest[0]}–${rest[rest.length - 1]}`;
    }
    return `${prefix}${rest.join("/")}`;
}

export function helpSections(platform: KeyPlatform): HelpSection[] {
    const entries = new Map<string, { category: KeyCategory; entry: HelpEntry; groupKeys: string[] }>();
    // Group the effective keys (user overrides first) back by row.
    const byRow = new Map<object, { row: (typeof rowsList)[number]["row"]; keys: string[] }>();
    const rowsList = effectiveRows(platform);
    for (const { row, source } of rowsList) {
        const e = byRow.get(row) ?? { row, keys: [] as string[] };
        e.keys.push(source);
        byRow.set(row, e);
    }
    for (const { row, keys } of byRow.values()) {
        if (row.devOnly) continue;
        const id = row.helpGroup ?? row.command;
        let e = entries.get(id);
        if (!e) {
            e = { category: row.category, entry: { label: row.helpGroup ? groupName(row.helpGroup) : rowLabel(row), keys: [], command: row.command }, groupKeys: [] };
            entries.set(id, e);
        }
        if (row.helpGroup) {
            e.groupKeys.push(formatKey(keys[0], platform));
        } else {
            const inTerminal = row.when === "terminalFocus" && row.category !== "Terminal";
            for (const k of keys.slice(0, 2)) {
                const key = formatKey(k, platform);
                e.entry.keys.push(inTerminal ? t("keys.help.inTerminal", { key }) : key);
            }
        }
    }
    // What the person changed: the default beside a key they replaced, and a command they left with no key.
    const defaultsOf = (keys: string[]) => keys.slice(0, 2).map((k) => formatKey(k, platform));
    for (const v of bindingsView(platform)) {
        if (v.devOnly) continue;
        const known = entries.get(v.helpGroup ?? v.command);
        if (known) {
            if (!v.helpGroup && v.changed && v.defaults.length > 0) known.entry.defaults = defaultsOf(v.defaults);
        } else if (v.unbound && v.changed) {
            const entry: HelpEntry = { label: v.helpGroup ? groupName(v.helpGroup) : v.label, keys: [], command: v.command, unbound: true };
            if (v.defaults.length > 0 && !v.helpGroup) entry.defaults = defaultsOf(v.defaults);
            entries.set(v.helpGroup ?? v.command, { category: v.category, entry, groupKeys: [] });
        }
    }
    const sections = new Map<KeyCategory, HelpEntry[]>();
    for (const { category, entry, groupKeys } of entries.values()) {
        if (groupKeys.length > 0) entry.keys = [compactKeys(groupKeys)];
        if (!sections.has(category)) sections.set(category, []);
        sections.get(category)!.push(entry);
    }
    return CATEGORY_ORDER.filter((c) => sections.has(c)).map((category) => ({ category, entries: sections.get(category)! }));
}

/** macOS key symbols by name, for the Help pane's filter (SPEC_HELP_PANE_FILTER_2026_10_08.md §3). */
const KEY_SYMBOL_WORDS: Record<string, string> = {
    "⌘": "cmd command",
    "⇧": "shift",
    "⌥": "opt option alt",
    "⌃": "ctrl control",
    "↑": "up arrow",
    "↓": "down arrow",
    "←": "left arrow",
    "→": "right arrow",
    "⏎": "enter return",
    "↩": "enter return",
    "⌫": "backspace delete",
    "⎋": "esc escape",
};

/** A key label plus the names of the symbols in it, so "cmd shift w" finds "⇧⌘W". */
export function keyLabelWords(label: string): string {
    let words = label;
    for (const ch of label) {
        const named = KEY_SYMBOL_WORDS[ch];
        if (named) words += " " + named;
    }
    return words;
}
