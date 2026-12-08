// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An in-memory stand-in for `ui-pref.ts` in the tests of the modules that keep a preference: settings are a map, a value
// read is the map's, else the old browser value (until the key has been written), and a write puts the value in the map.
//
//   vi.mock("@/app/store/ui-pref", async () => (await import("@/app/store/ui-pref-test-utils")).fakeUiPref());

import { createSignal } from "solid-js";

export function fakeUiPref() {
    const [values, setValues] = createSignal<Record<string, unknown>>({});
    const written = new Set<string>();
    const writes: [string, unknown][] = [];
    return {
        getSettingPref: (key: string, legacy: () => unknown) => {
            const v = values()[key];
            if (v !== undefined) return v;
            if (written.has(key)) return undefined;
            try {
                return legacy();
            } catch {
                return undefined;
            }
        },
        setSettingPref: (key: string, value: unknown) => {
            written.add(key);
            writes.push([key, value]);
            setValues((prev) => ({ ...prev, [key]: value ?? undefined }));
        },
        resetSettingPrefsForTests: () => {
            written.clear();
            writes.length = 0;
            setValues({});
        },
        /** What the tests look at: the settings as they stand, and every write in order. */
        fakeSettings: () => values(),
        fakeWrites: () => writes,
    };
}
