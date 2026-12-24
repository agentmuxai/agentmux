// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One place the pairing panels make their calls from: it keeps the words of the last refusal where the person sees them, and reads the
// list again after each call, so a panel never shows a state the machine has left.

import { t } from "@/app/i18n/i18n";
import { createSignal, type Accessor } from "solid-js";
import { unreachableHint } from "./lan-pairing-model";
import type { PairingAction, PairingState } from "./lan-pairing-state";

export interface PairingActor {
    /** Make a call. Resolves with srv's answer, or `undefined` after the refusal's words are in `error`. */
    run<T = unknown>(args: PairingAction): Promise<T | undefined>;
    busy: Accessor<boolean>;
    /** srv's own sentence for the last refusal (reworded when the other machine could not be reached), or "". */
    error: Accessor<string>;
    clearError(): void;
}

export function createActor(state: Pick<PairingState, "refresh" | "act">): PairingActor {
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal("");
    return {
        busy,
        error,
        clearError: () => setError(""),
        async run<T>(args: PairingAction): Promise<T | undefined> {
            setBusy(true);
            setError("");
            try {
                return (await state.act(args)) as T;
            } catch (err) {
                const why = err instanceof Error ? err.message : String(err);
                const hint = unreachableHint(why);
                setError(hint ? `${t("lanPairing.unreachableOther")} ${hint}` : why);
                return undefined;
            } finally {
                setBusy(false);
                await state.refresh();
            }
        },
    };
}
