// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Move in routes, called with the panel's auth headers. */

import { authHeaders } from "@/app/store/auth-headers";
import { getWebServerEndpoint } from "@/util/endpoints";

export async function post<T>(route: string, body: unknown): Promise<T> {
    const res = await fetch(`${getWebServerEndpoint()}${route}`, {
        method: "POST",
        headers: authHeaders({ "Content-Type": "application/json" }),
        body: JSON.stringify(body),
    });
    const json = await res.json().catch(() => null);
    if (!res.ok || !json?.ok) {
        throw new Error((json?.error as string | undefined) ?? `HTTP ${res.status}`);
    }
    return json as T;
}
