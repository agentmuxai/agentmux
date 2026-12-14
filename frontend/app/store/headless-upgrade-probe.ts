// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Does the new version answer? Asked of the server's public health route, which needs no sign-in: a Headless page that
// was signed in to the old server may not be to the new one, and then the page's own connection (`srvinfo`) never says
// the new version, though it is up (docs/specs/SPEC_HEADLESS_UPGRADES_ITSELF_2026_12_03.md §4.2).

/** What one request to the server's health route found. */
export type Probe = {
    /** Anything answered (any status). */
    reachable: boolean;
    /** The version that answered, from the body or from the version every response carries; null when it said none. */
    version: string | null;
};

/** How long one request may take: a host that accepts the connection and never answers is "not reachable", not a wait without end. */
export const PROBE_TIMEOUT_MS = 5_000;

/** The header every response of the server carries. */
const VERSION_HEADER = "x-agentmux-srv-version";

/** The version in a health answer: its body's `version`, else the response's version header. Pure, for the tests. */
export function versionFrom(body: unknown, header: string | null): string | null {
    const v = (body as { version?: unknown } | null)?.version;
    if (typeof v === "string" && v !== "") return v;
    return header != null && header !== "" ? header : null;
}

/** Ask the server's health route, from the page's own origin, never from a cache. A refused connection is `reachable: false`. */
export async function probeServerVersion(doFetch: typeof fetch = (input, init) => fetch(input, init)): Promise<Probe> {
    try {
        const res = await doFetch("/health", { cache: "no-store", credentials: "omit", signal: AbortSignal.timeout(PROBE_TIMEOUT_MS) });
        const body: unknown = await res.json().catch(() => null);
        return { reachable: true, version: versionFrom(body, res.headers.get(VERSION_HEADER)) };
    } catch {
        return { reachable: false, version: null };
    }
}
