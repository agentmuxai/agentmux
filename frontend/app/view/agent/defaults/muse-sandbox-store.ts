// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the app knows about Muse Code's Windows sandbox on this computer, in one place, so the notice that explains the setup
 * and the Create button that waits for it read the same answer. Only Windows has a setup to be done.
 *
 * A Muse agent cannot be created while the check says the setup is still to be done (`setup_required`), or while the check
 * is still running: an agent made first would open with a shell that cannot run commands. A check that cannot be read
 * (`unknown`: no Muse found, output not understood) blocks nothing, so a machine whose answer AgentMux cannot read is never
 * locked out of Muse Code; the notice still asks.
 */

import { srvOnWindows } from "@/app/store/srv-info";
import { createSignal } from "solid-js";
import { readMuseSandboxState, type MuseSandboxState } from "./muse-sandbox-state";

type MuseSandboxKnown = MuseSandboxState | "checking";

const [state, setState] = createSignal<MuseSandboxKnown>("unknown");
let latest = 0;

export const museSandboxState = state;

/**
 * Read the state again. A newer read wins over an older one still in flight; the state reads "checking" meanwhile, unless
 * `quiet` (a poll must not flicker the notice).
 */
export async function refreshMuseSandbox(quiet = false): Promise<MuseSandboxState> {
    const mine = ++latest;
    if (!quiet) setState("checking");
    const found = await readMuseSandboxState();
    // A quiet poll whose read failed (`unknown`) keeps the last known answer: one failed read mid-setup must not
    // erase a known `setup_required` and let Create stop waiting. Only a settled answer is kept — a `checking` left
    // by a deliberate read this poll superseded is no answer, and keeping it would strand Create waiting. The caller
    // still gets what the read found.
    const prev = state();
    const keep = quiet && found === "unknown" && (prev === "setup_required" || prev === "ready");
    if (mine === latest && !keep) setState(found);
    return found;
}

/** How often the state is read while a setup the person started is still running, and for how long at most. */
const POLL_MS = 4000;
const POLL_FOR_MS = 5 * 60_000;

/**
 * After the person started the setup: read the state every few seconds until it says set up, so Create opens by itself
 * when the setup ends. Returns the function that stops it (a notice that is gone stops asking).
 */
export function watchMuseSandboxUntilReady(): () => void {
    let stopped = false;
    const until = Date.now() + POLL_FOR_MS;
    const tick = async () => {
        if (stopped || Date.now() > until) return;
        const found = await refreshMuseSandbox(true);
        if (!stopped && found !== "ready") setTimeout(() => void tick(), POLL_MS);
    };
    setTimeout(() => void tick(), POLL_MS);
    return () => {
        stopped = true;
    };
}

/** Whether Create waits for the setup: Windows, and the check says it is still to be done (or is still being read). */
export function museSandboxBlocksCreate(): boolean {
    return srvOnWindows() && (state() === "setup_required" || state() === "checking");
}

/** Whether the Muse Code entry should say "Setup needed": Windows, and the check says the setup is still to be done. */
export function museSandboxSetupNeeded(): boolean {
    return srvOnWindows() && state() === "setup_required";
}

/** Test seam: put the state back where a fresh app starts. */
export function resetMuseSandboxForTest(next: MuseSandboxKnown = "unknown"): void {
    latest++;
    setState(next);
}
