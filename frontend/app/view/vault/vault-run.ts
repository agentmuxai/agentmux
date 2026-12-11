// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Reveal card's one-at-a-time runner: which action is busy, and the error or notice it leaves.

import { createSignal } from "solid-js";

import { errorText } from "./vault-action";

export function createRunner() {
    const [busy, setBusy] = createSignal<string | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [notice, setNotice] = createSignal<string | null>(null);
    // "cancelled" is the person dismissing the OS prompt: not an error.
    const run = async (key: string, what: () => Promise<void>) => {
        setBusy(key);
        setError(null);
        setNotice(null);
        try {
            await what();
        } catch (e) {
            const m = errorText(e);
            if (!/\bcancelled\b/i.test(m)) setError(m);
        } finally {
            setBusy(null);
        }
    };
    return { busy, error, notice, setNotice, run };
}
