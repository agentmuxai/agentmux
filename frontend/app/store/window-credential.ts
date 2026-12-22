// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The window's own credential for srv's service route and websocket (docs/specs/SPEC_WINDOW_OWN_CREDENTIAL_2026_11_25.md). The host
// holds it and gives it to this page; the instance key an agent's tools carry does not open either channel.

import { getApi } from "@/util/app-api";
import { fetch } from "@/util/fetchutil";
import { AUTH_KEY_HEADER } from "@/util/sharedconst";
import { authHeaders } from "./auth-headers";

/** How many times the host is asked for the credential, and how long between asks: srv answers the host's registration a moment
 *  after the host starts or restarts it, and a window can ask first. */
const ASKS = 3;
const ASK_GAP_MS = 250;
/** After the host had none to give, how long before it is asked again, so a window with no credential does not wait on every call. */
const NONE_FOR_MS = 1000;

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

let held: string | null = null;
let noneUntil = 0;

async function askHost(): Promise<string | null> {
    const ask = getApi()?.getWindowKey;
    if (!ask) return null;
    for (let i = 0; i < ASKS; i++) {
        const key = await ask().catch(() => null);
        if (key) return key;
        if (i < ASKS - 1) await sleep(ASK_GAP_MS);
    }
    return null;
}

/** The window credential, asked of the host once and kept until srv refuses it. Null when this window has none (a browser host, an
 *  older host, or a host srv has not answered yet). */
export async function windowKey(): Promise<string | null> {
    if (held) return held;
    if (Date.now() < noneUntil) return null;
    held = await askHost();
    if (!held) noneUntil = Date.now() + NONE_FOR_MS;
    return held;
}

/** Forget the credential kept, so the next use asks the host again (srv started anew, or refused it). */
export function forgetWindowKey(): void {
    held = null;
    noneUntil = 0;
}

/** A host window that has no credential to show: srv's service route is the window's, and the instance key an agent's tools carry is
 *  not a window's, so the call is not sent with it. The caller's own retry asks the host again. */
export class WindowCredentialMissingError extends Error {
    constructor() {
        super("srv's service route needs the window's credential, which the host has not given this window yet");
        this.name = "WindowCredentialMissingError";
    }
}

/** The headers of a service call. A window whose host can give it a credential shows that and nothing else; a page with no such
 *  host (a browser signed in by a session) sends what `authHeaders` gives it. */
function keyed(key: string | null, extra: Record<string, string>): Record<string, string> {
    if (key) return { ...extra, [AUTH_KEY_HEADER]: key };
    if (getApi()?.getWindowKey) throw new WindowCredentialMissingError();
    return authHeaders(extra);
}

/** The credential to send now: a string; null when there is none to wait for; undefined when the host must be asked first. */
function readyKey(): string | null | undefined {
    if (held) return held;
    if (!getApi()?.getWindowKey) return null;
    if (Date.now() < noneUntil) return null;
    return undefined;
}

/**
 * `fetch` for srv's service route: the window credential in the header; a page with no host to give one (a browser signed in by a
 * session) sends its session as `authHeaders` does. A window whose host has none to give yet is refused here
 * ({@link WindowCredentialMissingError}), never sent with the instance key. When srv refuses the credential it asks the host again
 * and sends once more, for a srv that was started anew. A request with nothing to wait for is sent at once.
 */
export function fetchService(url: string, init: RequestInit & { headers?: Record<string, string> } = {}): Promise<Response> {
    const { headers: extra = {}, ...rest } = init;
    const send = (key: string | null) => {
        try {
            return fetch(url, { ...rest, headers: keyed(key, extra) });
        } catch (e) {
            return Promise.reject(e);
        }
    };
    const attempt = (key: string | null): Promise<Response> =>
        send(key).then(async (resp) => {
            if (resp?.status !== 401 || key === null) return resp;
            forgetWindowKey();
            const again = await windowKey();
            return again === null || again === key ? resp : send(again);
        });
    const ready = readyKey();
    return ready === undefined ? windowKey().then(attempt) : attempt(ready);
}
