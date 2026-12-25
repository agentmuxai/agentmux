// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a sandboxed widget's pane asks srv for, on the pane's session with srv.
 *
 * A call goes over the window's socket, which carries at most 5 MB a message and the person's keystrokes besides; a big one
 * goes over HTTP instead (`POST /agentmux/widget/call`: same request, same checks).
 */

import { authHeaders } from "@/app/store/auth-headers";
import { RpcApi } from "@/app/store/rpc-api";
import type { WidgetPackageInfo } from "@/app/store/rpc-api/widgets";
import { TabRpcClient } from "@/app/store/rpc-util";
import { getWebServerEndpoint } from "@/util/endpoints";
import { b64, BridgeError, bridgeErrorOf, ERR, type BridgeHost } from "./widget-bridge";

/** Text of a call from here on goes over HTTP. A character is at most 6 bytes as JSON, so what stays is under the socket's 5 MB. */
export const BIG_CALL_CHARS = 800_000;

const textOf = (params: Record<string, unknown>): number =>
    Object.values(params).reduce<number>((n, v) => n + (typeof v === "string" ? v.length : 0), 0);

/** The params of a big call as they travel. A `net.fetch` text goes as base64, which srv sends as the same bytes: a character can
 *  take 6 bytes as JSON, and 10 MB of those is more than the route takes. */
function packed(method: string, params: Record<string, unknown>): Record<string, unknown> {
    const { body, ...rest } = params;
    if (method !== "net.fetch" || typeof body !== "string" || rest.bodyBase64 != null) return params;
    return { ...rest, bodyBase64: b64.encode(new TextEncoder().encode(body)) };
}

/** One HTTP request to srv. Whatever goes wrong is a `BridgeError`: srv's own refusal, or what became of the request. */
async function request(path: string, init: RequestInit & { headers: Record<string, string> }): Promise<Response> {
    let r: Response;
    try {
        r = await fetch(`${getWebServerEndpoint()}${path}`, { ...init, headers: authHeaders(init.headers) });
    } catch (e) {
        throw new BridgeError(ERR.NETWORK_ERROR, `the request didn't reach AgentMux: ${e instanceof Error ? e.message : String(e)}`);
    }
    if (r.ok) return r;
    const refusal = (await r.json().catch(() => null))?.error;
    if (typeof refusal === "string") throw bridgeErrorOf(refusal);
    if (r.status === 413) throw new BridgeError(ERR.LIMIT_EXCEEDED, "the request is too large", { limit: "request" });
    throw new BridgeError(ERR.INTERNAL, `AgentMux answered ${r.status}`);
}

/**
 * The calls srv answers. The session is opened on the first such call; srv checks every call against the package again. srv
 * keeps sessions in memory, so after a restart the old one is gone: a new one goes through the same package check, and the
 * refused call, which never ran, is made once more.
 */
export function widgetSession(
    pkg: WidgetPackageInfo,
    blockId: string
): Required<Pick<BridgeHost, "srv">> & { end: () => void } {
    let session: Promise<string> | null = null;
    const sessionToken = (): Promise<string> =>
        (session ??= RpcApi.WidgetsSessionCommand(TabRpcClient, { id: pkg.id, hash: pkg.hash, blockid: blockId })
            .then((r) => r.token)
            .catch((e) => {
                session = null;
                throw bridgeErrorOf(e);
            }));
    const onSession = async <T>(run: (token: string) => Promise<T>): Promise<T> => {
        const used = sessionToken();
        try {
            return await run(await used);
        } catch (e) {
            const error = bridgeErrorOf(e);
            if (!error.message.includes("session ended")) throw error;
            if (session === used) session = null;
            try {
                return await run(await sessionToken());
            } catch (again) {
                throw bridgeErrorOf(again);
            }
        }
    };
    return {
        srv: (method, params) =>
            onSession(async (token) => {
                if (textOf(params) < BIG_CALL_CHARS) return (await RpcApi.WidgetsCallCommand(TabRpcClient, { token, method, params })).result;
                const body = JSON.stringify({ token, method, params: packed(method, params) });
                const r = await request("/agentmux/widget/call", { method: "POST", headers: { "Content-Type": "application/json" }, body });
                return (await r.json()).result;
            }),
        end: () => void session?.then((token) => RpcApi.WidgetsEndSessionCommand(TabRpcClient, { token })).catch(() => {}),
    };
}
