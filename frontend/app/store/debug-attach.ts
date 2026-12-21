// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The status bar's copy of "an agent is attached to this instance" (docs/specs/SPEC_ATTACH_TO_LIVE_INSTANCE_2026_12_19.md, section 4):
// who is attached, at which level, and the time left, with the person's Stop. srv keeps the attach and the lease; this window reads
// it when srv says the set changed (`debug:attach:changed`, sent when an attach begins or ends) and presses Stop for the person.
// The state routes are the app's own: an agent cannot call them.

import { createSignal } from "solid-js";
import { authHeaders } from "@/app/store/auth-headers";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { getWebServerEndpoint } from "@/util/endpoints";

export interface AttachLease {
    agent: string;
    levels: string[];
    seconds_left: number;
}

/** What a read of the state answered, and when it was read (the seconds left count down from there). */
export interface AttachState {
    leases: AttachLease[];
    readAt: number;
}

/** How often the window asks anyway while it is in view: only so a missed event (a socket that dropped) is put right in a minute. */
export const FALLBACK_MS = 60_000;

const [state, setState] = createSignal<AttachState>({ leases: [], readAt: 0 });

/** Who is attached now (empty when nobody is). */
export const debugAttach = state;

/** The answer of the state route as the window keeps it; anything that is not the expected shape is nobody attached. */
export function parseState(answer: unknown, readAt: number): AttachState {
    const rows = (answer as { leases?: unknown } | null)?.leases;
    if (!Array.isArray(rows)) return { leases: [], readAt };
    const leases = rows
        .filter((r): r is Record<string, unknown> => !!r && typeof r === "object")
        .map((r) => ({
            agent: typeof r.agent === "string" ? r.agent : "an agent",
            levels: Array.isArray(r.levels) ? r.levels.filter((l): l is string => typeof l === "string") : [],
            seconds_left: typeof r.seconds_left === "number" ? Math.max(0, r.seconds_left) : 0,
        }));
    return { leases, readAt };
}

/** The time left of a lease at `now`, in whole minutes rounded up (a lease with seconds left says 1). */
export function minutesLeft(lease: AttachLease, readAt: number, now: number): number {
    const left = lease.seconds_left - (now - readAt) / 1000;
    return left <= 0 ? 0 : Math.ceil(left / 60);
}

async function read(): Promise<void> {
    try {
        const res = await fetch(`${getWebServerEndpoint()}/api/v1/debug-attach/state`, { headers: authHeaders() });
        if (res.ok) setState(parseState(await res.json(), Date.now()));
    } catch {
        // srv did not answer: the chip keeps what it showed until the next read.
    }
}

let started = false;

/** Starts the reading once for the window. Reads at once and whenever srv says the set changed, and every `FALLBACK_MS` while in view. */
export function startDebugAttach(): void {
    if (started || typeof document === "undefined") return;
    started = true;
    void read();
    onMuxEvent(WpsEvent.DebugAttachChanged, () => void read());
    setInterval(() => {
        if (document.visibilityState === "visible") void read();
    }, FALLBACK_MS);
}

/** The person's Stop: ends every attach at once, and the chip goes. */
export async function stopDebugAttach(): Promise<void> {
    const res = await fetch(`${getWebServerEndpoint()}/api/v1/debug-attach/stop`, {
        method: "POST",
        headers: authHeaders({ "Content-Type": "application/json" }),
        body: "{}",
    });
    if (!res.ok) throw new Error(`Stop was refused (${res.status})`);
    setState({ leases: [], readAt: Date.now() });
}
