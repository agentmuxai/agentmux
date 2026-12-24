// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What every Vault dialog does around a call that can fail: lock its buttons while the call runs, and show why it
// failed. One copy, so a change to the lock or to the error line is made once.

import { createSignal, type Accessor, type Setter } from "solid-js";

/** A failure as the text an error line shows: an Error's message, anything else as it prints. */
export const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

export interface AsyncAction {
    /** A call is running: the dialog's buttons wait. */
    busy: Accessor<boolean>;
    /** Why the last call failed, or a message the dialog set itself. */
    error: Accessor<string | null>;
    setError: Setter<string | null>;
    /** Runs `what` under the lock. A throw becomes the error line and is not rethrown; the answer says whether
     *  `what` ran through. While one run is going another is not started (Enter pressed again is one save), and
     *  answers `false`. */
    run: (what: () => Promise<unknown>) => Promise<boolean>;
}

export interface AsyncActionOptions {
    /** Start locked, for a dialog whose first call is made as it opens. */
    busy?: boolean;
    /** Leave the last failure on screen while the next try runs; without it a new run clears the line first. */
    keepError?: boolean;
    /** Start a run while others go, each adding to what is shown (files read as more are dropped in). */
    overlap?: boolean;
}

export function createAsyncAction(opts: AsyncActionOptions = {}): AsyncAction {
    const [busy, setBusy] = createSignal(opts.busy ?? false);
    const [error, setError] = createSignal<string | null>(null);
    // Counted apart from `busy`, which a dialog may start with before it has made a call.
    let running = 0;
    const run = async (what: () => Promise<unknown>): Promise<boolean> => {
        if (running > 0 && !opts.overlap) return false;
        running++;
        setBusy(true);
        if (!opts.keepError) setError(null);
        try {
            await what();
            return true;
        } catch (e) {
            setError(errorText(e));
            return false;
        } finally {
            running--;
            setBusy(running > 0);
        }
    };
    return { busy, error, setError, run };
}
