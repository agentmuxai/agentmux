// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getApi } from "@/util/app-api";
import { getWebServerEndpoint } from "@/util/endpoints";
import { AUTH_KEY_HEADER } from "@/util/sharedconst";

/** How many times the host is asked for the window credential, and how long between asks: srv answers the host's registration
 *  a moment after the host starts or restarts it, and a window can ask first. */
const ASKS = 3;
const ASK_GAP_MS = 250;
/** How long srv has to give a ticket: past it the connection opens with the key, as it does when no ticket comes. */
const TICKET_TIMEOUT_MS = 5000;

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

async function windowKey(): Promise<string | null> {
    const ask = getApi().getWindowKey;
    if (!ask) return null;
    for (let i = 0; i < ASKS; i++) {
        const key = await ask().catch(() => null);
        if (key) return key;
        if (i < ASKS - 1) await sleep(ASK_GAP_MS);
    }
    return null;
}

/**
 * A single-use ticket to open one `/ws` connection with: the window credential the host holds is shown to srv's service route in a
 * header, and the socket's URL carries only the ticket. Read again at every connect. Null when this window has no credential (a
 * browser host, an older host) or srv gives no ticket; the connection is then opened with the key, as before.
 */
export async function windowSocketTicket(): Promise<string | null> {
    const key = await windowKey();
    if (!key) return null;
    try {
        const resp = await fetch(getWebServerEndpoint() + "/agentmux/service", {
            method: "POST",
            headers: { "Content-Type": "application/json", [AUTH_KEY_HEADER]: key },
            body: JSON.stringify({ service: "window_credential", method: "IssueWsTicket", args: [], uicontext: null }),
            signal: AbortSignal.timeout(TICKET_TIMEOUT_MS),
        });
        if (!resp.ok) return null;
        const answer = await resp.json();
        const ticket = answer?.success ? answer.data?.ticket : null;
        return typeof ticket === "string" && ticket ? ticket : null;
    } catch {
        return null;
    }
}
