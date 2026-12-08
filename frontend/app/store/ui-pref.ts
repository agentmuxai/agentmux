// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A person's UI preference kept in settings, not in the browser's storage.
//
// `localStorage` belongs to one browser at one address (the port too), and on the desktop to one version's cache folder.
// A preference kept there is lost when the person opens AgentMux Web in another browser or at another address, clears site
// data, or upgrades without the cache being carried. Settings live in the channel's config folder, which every upgrade
// keeps, and are the same in every window and browser.
//
// A value read here is the setting's, else what an earlier version left in `localStorage` under `legacy` (read once, and
// copied into settings as soon as settings have loaded, so it is kept from then on). A value written goes to settings
// and is the one read back at once, before the write has come round as a settings change.

import { createSignal, type Accessor, type Setter } from "solid-js";
import { getSettingsKeyAtom } from "@/app/store/block-atom-cache";
import { fullConfigAtom } from "@/app/store/config-signals";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { fireAndForget } from "@/util/util";

type Pending = { base: unknown; value: unknown };

const pending = new Map<string, [Accessor<Pending | null>, Setter<Pending | null>]>();
/** Keys whose old browser value is finished with: read, adopted into settings, or overwritten. */
const legacyDone = new Set<string>();
const legacyCache = new Map<string, unknown>();

function pendingOf(key: string): [Accessor<Pending | null>, Setter<Pending | null>] {
    let p = pending.get(key);
    if (!p) {
        p = createSignal<Pending | null>(null);
        pending.set(key, p);
    }
    return p;
}

const same = (a: unknown, b: unknown): boolean => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);

/**
 * The preference `key`: what settings hold, else the value an older version kept in the browser (`legacy`, which returns
 * undefined when there is none). undefined when neither has one. Reactive.
 */
export function getSettingPref<K extends keyof SettingsType>(key: K, legacy: () => SettingsType[K] | undefined): SettingsType[K] | undefined {
    const stored = getSettingsKeyAtom(key)();
    const wrote = pendingOf(key)[0]();
    // A write that has not come back yet shows; once settings change (to it, or to another window's value) settings rule.
    if (wrote && same(wrote.base, stored)) return wrote.value as SettingsType[K];
    if (stored !== undefined && stored !== null) return stored;
    if (legacyDone.has(key)) return undefined;
    if (!legacyCache.has(key)) {
        let old: unknown;
        try {
            old = legacy();
        } catch {
            // Storage blocked or unreadable: there is nothing to carry over.
        }
        legacyCache.set(key, old);
    }
    const old = legacyCache.get(key) as SettingsType[K] | undefined;
    // Settings have loaded and hold nothing: keep the old value from now on, once.
    if (old !== undefined && fullConfigAtom() != null) {
        legacyDone.add(key);
        queueMicrotask(() => setSettingPref(key, old));
    }
    return old;
}

/** Sets the preference for every window and browser. `null` removes it. */
export function setSettingPref<K extends keyof SettingsType>(key: K, value: SettingsType[K] | null): void {
    legacyDone.add(key);
    pendingOf(key)[1]({ base: getSettingsKeyAtom(key)(), value: value ?? undefined });
    fireAndForget(async () => {
        await RpcApi.SetConfigCommand(TabRpcClient, { [key]: value } as unknown as SettingsType);
    });
}

/** For the tests: forget what was read and written, as a new page would. */
export function resetSettingPrefsForTests(): void {
    pending.clear();
    legacyDone.clear();
    legacyCache.clear();
}
