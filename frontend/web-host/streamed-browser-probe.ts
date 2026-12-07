// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Does the server this tab is signed in to offer streamed Browser panes? A plain request to the route is answered 200 with
// `{ "streamed_browser": true | false }` (a 404 would be logged by the browser as a failed load on every page of a server
// without them). A server from before that answered "upgrade required" (426) when it had them and 404 when it did not; 426
// still counts as on. A server that cannot be asked, or does not answer in time, is taken to have none: the pane then
// shows its usual notice.

import { SESSION_HEADER } from "@/util/sharedconst";

const ROUTE = "/agentmux/streamed-browser";
/** The app's own start waits only seconds for the host API: the server is not asked for longer. */
const PROBE_LIMIT_MS = 2000;

export async function streamedBrowserAvailable(
    token: string | undefined,
    fetchImpl: (input: string, init: RequestInit) => Promise<{ status: number; json?: () => Promise<unknown> }> = (input, init) => fetch(input, init)
): Promise<boolean> {
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), PROBE_LIMIT_MS);
    try {
        const headers: Record<string, string> = token ? { [SESSION_HEADER]: token } : {};
        const resp = await fetchImpl(ROUTE, { headers, credentials: "same-origin", signal: ctl.signal });
        if (resp.status === 426) return true;
        if (resp.status !== 200 || !resp.json) return false;
        const body = (await resp.json()) as { streamed_browser?: unknown } | null;
        return body?.streamed_browser === true;
    } catch {
        return false;
    } finally {
        clearTimeout(timer);
    }
}
