// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Pure config/settings signals with no dependencies on other store modules.
// Extracted from global.ts so that block-atom-cache.ts can import them without
// creating a cycle (global.ts → block-atom-cache.ts → global.ts).

import { createMemo, createSignal } from "solid-js";

export const [fullConfigAtom, setFullConfigAtom] = createSignal<FullConfigType>(null);

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
type SavedSetting = { present: boolean; value: unknown };
type PendingSetting = SavedSetting & { confirmed: boolean; sequence: number };
const savedSettings = new Map<string, SavedSetting>();
const pendingSettings = new Map<string, PendingSetting>();
let nextSettingSequence = 0;

function sameSettingValue(a: unknown, b: unknown): boolean {
    if (Object.is(a, b)) return true;
    try {
        return JSON.stringify(a) === JSON.stringify(b);
    } catch {
        return false;
    }
}

function rememberSavedSettings(config: FullConfigType): void {
    savedSettings.clear();
    const settings = (config?.settings ?? {}) as Record<string, unknown>;
    for (const [key, value] of Object.entries(settings)) savedSettings.set(key, { present: true, value });
    for (const [key, pending] of pendingSettings) {
        const saved = savedSettings.get(key);
        pending.confirmed = saved ? saved.present === pending.present && sameSettingValue(saved.value, pending.value) : !pending.present;
    }
}

/**
 * `next`, with every part that says what the same part of `prev` says replaced by `prev`'s own object; `prev`
 * itself when nothing differs. Both are plain JSON values (a `config` event's payload). Neither is changed: a
 * part that differs is a new object that shares its unchanged children with `prev`.
 *
 * It is what lets a reader of one part of the config stay asleep when another part changes: a memo of
 * `fullConfigAtom()?.widgets`, of `settingsAtom()` or of one setting that is a list sees the object it had.
 */
export function keepUnchanged<T>(prev: T, next: T): T {
    if (Object.is(prev, next)) return prev;
    if (Array.isArray(prev) && Array.isArray(next)) {
        let same = prev.length === next.length;
        const out = next.map((item, i) => {
            const kept = i < prev.length ? keepUnchanged(prev[i], item) : item;
            if (kept !== prev[i]) same = false;
            return kept;
        });
        return same ? prev : (out as T);
    }
    if (isRecord(prev) && isRecord(next)) {
        const prevKeys = Object.keys(prev);
        const nextKeys = Object.keys(next);
        // The order of the keys counts: a reader may list them in it.
        let same = prevKeys.length === nextKeys.length;
        // Entries, not assignments: a key named `__proto__` must stay a key of its own, as the parsed config has it.
        const out: [string, unknown][] = [];
        for (let i = 0; i < nextKeys.length; i++) {
            const key = nextKeys[i];
            const had = Object.hasOwn(prev, key);
            const kept = had ? keepUnchanged(prev[key], next[key]) : next[key];
            if (!had || kept !== prev[key] || prevKeys[i] !== key) same = false;
            out.push([key, kept]);
        }
        return same ? prev : (Object.fromEntries(out) as T);
    }
    return next;
}

/**
 * Take the config srv just sent. srv sends the whole config on every change, and again when the file watcher
 * sees the write it made itself, so most of each event (often all of it) says what is known already: only the
 * parts that differ get a new object, and an event that changes nothing wakes no reader at all.
 */
export function applyFullConfig(next: FullConfigType): void {
    rememberSavedSettings(next);
    setFullConfigAtom((prev) => keepUnchanged(prev, next));
}

/**
 * Show one setting at once, before srv has written it (`null` removes it). The returned call puts the last value srv
 * sent back, unless a newer pick or a later server value has superseded it.
 */
export function showSetting(key: string, value: unknown): () => void {
    const saved = savedSettings.get(key) ?? { present: false, value: undefined };
    const pending: PendingSetting = {
        ...saved,
        confirmed: false,
        sequence: ++nextSettingSequence,
    };
    pendingSettings.set(key, pending);
    const put = (config: FullConfigType, present: boolean, v: unknown): FullConfigType => {
        const settings: Record<string, unknown> = { ...(config.settings as Record<string, unknown>) };
        if (present) settings[key] = v;
        else delete settings[key];
        return { ...config, settings: settings as SettingsType };
    };
    setFullConfigAtom((prev) => {
        if (!prev) return prev;
        return put(prev, value !== null, value);
    });
    return () => {
        if (pendingSettings.get(key) !== pending || pending.confirmed) return;
        const savedNow = savedSettings.get(key);
        const shown = value !== null;
        if (savedNow && savedNow.present === shown && sameSettingValue(savedNow.value, value)) {
            pendingSettings.delete(key);
            return;
        }
        if (!savedNow && !shown) {
            pendingSettings.delete(key);
            return;
        }
        setFullConfigAtom((prev) => {
            if (!prev) return prev;
            const now = (prev.settings as Record<string, unknown> | undefined)?.[key];
            return now === (shown ? value : undefined) && (shown || !Object.hasOwn(prev.settings ?? {}, key))
                ? put(prev, pending.present, pending.value)
                : prev;
        });
        pendingSettings.delete(key);
    };
}

export const settingsAtom = createMemo<SettingsType>(() => fullConfigAtom()?.settings ?? ({} as SettingsType));

// Browser pane start page — rides GetFullConfig's `browserstartpage` field
// (populated at boot, live-updated on WpsEvent.Config, same as every other
// config-derived signal here) rather than a dedicated fetch, so a new
// browser pane can read it synchronously with zero added round trips. See
// docs/specs/SPEC_BROWSER_PANE_START_PAGE_2026_09_16.md §3.1/§3.3.
export const browserStartPageAtom = createMemo<string | null>(() => fullConfigAtom()?.browserstartpage ?? null);

export const hasCustomAIPresetsAtom = createMemo<boolean>(() => {
    const fullConfig = fullConfigAtom();
    if (!fullConfig?.presets) return false;
    for (const presetId in fullConfig.presets) {
        if (presetId.startsWith("ai@") && presetId !== "ai@global" && presetId !== "ai@wave") {
            return true;
        }
    }
    return false;
});
