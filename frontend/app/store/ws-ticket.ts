// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { getWebServerEndpoint } from "@/util/endpoints";
import { AUTH_KEY_HEADER } from "@/util/sharedconst";
import { forgetWindowKey, windowKey } from "./window-credential";

/** How long srv has to give a ticket: past it there is none, and the connection asks again later (it is never opened with the key). */
const TICKET_TIMEOUT_MS = 5000;

/**
 * A single-use ticket to open one `/ws` connection with: the window credential the host holds is shown to srv's service route in a
 * header, and the socket's URL carries only the ticket. Read again at every connect. Null when this window has no credential yet or
 * srv gives no ticket; the connection then asks again after a wait (`WSControl.connectWithTicket`), not with the key.
 */
export async function windowSocketTicket(): Promise<string | null> {
    // The host is asked again at every connect: srv may have started anew since the last one.
    forgetWindowKey();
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
