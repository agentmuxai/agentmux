// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the status bar's dreams item shows (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
 * §7a.1): the dreams that run now and the agents whose retirement counts down. Read from the two records srv keeps (the
 * newest dreams, the Retiring list) and read again on `dreams:changed` and `agents:changed`, so nothing is polled; no model
 * is called and no agent is started. Offers waiting for a receiver are not here yet: they come with pollination.
 */
import { createSignal } from "solid-js";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

export type DreamsPulse = {
    /** Dreams being run or checked now. */
    running: number;
    /** Agents whose 24 hour countdown to retirement runs. */
    retiring: number;
    /** When the first of those countdowns ends, or null with none. */
    endsAtMs: number | null;
};

const NONE: DreamsPulse = { running: 0, retiring: 0, endsAtMs: null };
const HOUR_MS = 3_600_000;
const MINUTE_MS = 60_000;

/** The pulse of the newest dreams and the countdowns that run. */
export function pulseOf(dreams: readonly { state: string }[], retiring: readonly { ends_at_ms: number }[]): DreamsPulse {
    const running = dreams.filter((d) => d.state === "running" || d.state === "checking").length;
    const ends = retiring.map((r) => r.ends_at_ms);
    return { running, retiring: retiring.length, endsAtMs: ends.length ? Math.min(...ends) : null };
}

/** How long is left until `endsAtMs`: whole hours (rounded up) from an hour on, else minutes; never less than one minute. */
export function timeLeft(endsAtMs: number, now: number): { unit: "hours" | "minutes"; n: number } {
    const left = Math.max(endsAtMs - now, 0);
    if (left >= HOUR_MS) return { unit: "hours", n: Math.ceil(left / HOUR_MS) };
    return { unit: "minutes", n: Math.max(Math.ceil(left / MINUTE_MS), 1) };
}

/** The item is drawn only while something runs or counts down. */
export function pulseShown(p: DreamsPulse): boolean {
    return p.running > 0 || p.retiring > 0;
}

const [pulse, setPulse] = createSignal<DreamsPulse>(NONE);

/** The current pulse. Reactive. */
export const dreamsPulse = pulse;

let started = false;
let loading = false;
let again = false;

/** One read; a change that arrives while it runs makes exactly one more, so a burst of events is one or two reads. */
async function load(): Promise<void> {
    if (loading) {
        again = true;
        return;
    }
    loading = true;
    try {
        do {
            again = false;
            try {
                const [dreams, retire] = await Promise.all([
                    RpcApi.DreamsListCommand(TabRpcClient, { limit: 50 }),
                    RpcApi.AgentRetireCommand(TabRpcClient, { step: "retired" }),
                ]);
                const retiring = (retire?.answer as { retiring?: { ends_at_ms: number }[] } | undefined)?.retiring ?? [];
                setPulse(pulseOf(dreams?.dreams ?? [], retiring));
            } catch {
                // The bar works without this item: what was last read stays.
            }
        } while (again);
    } finally {
        loading = false;
    }
}

/** Starts the reads, once for the window's life. */
export function startDreamsPulse(): void {
    if (started) return;
    started = true;
    void load();
    onMuxEvent(WpsEvent.DreamsChanged, () => void load());
    onMuxEvent(WpsEvent.AgentsChanged, () => void load());
    onReconnectRefresh(() => void load());
}
