// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What a widget's pane sends to srv, and which way: a big call goes over HTTP, and whatever goes wrong
 *  there reaches the widget as an error with a code. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { WidgetPackageInfo } from "@/app/store/rpc-api/widgets";

const srv = vi.hoisted(() => ({ session: vi.fn(), call: vi.fn(), end: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { WidgetsSessionCommand: srv.session, WidgetsCallCommand: srv.call, WidgetsEndSessionCommand: srv.end } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://localhost:1" }));
vi.mock("@/app/store/auth-headers", () => ({ authHeaders: (h: object) => ({ ...h, "X-AuthKey": "key" }) }));

import { BridgeError, ERR, handleBridgeRequest, type BridgeHost } from "./widget-bridge";
import { BIG_CALL_CHARS, widgetSession } from "./widget-session";

const pkg = { id: "acme.draw", hash: "h" } as WidgetPackageInfo;
const http = vi.fn();
const answer = (body: unknown, status = 200, headers: Record<string, string> = {}) =>
    new Response(typeof body === "string" || body instanceof Uint8Array ? (body as BodyInit) : JSON.stringify(body), { status, headers });
const refusal = (code: number, message: string, data?: unknown) => ({ error: `widget-error:${JSON.stringify({ code, message, data })}` });
const caught = async (p: Promise<unknown>) => (await p.then(() => null, (e: unknown) => e)) as BridgeError;
const big = { url: "https://api.example.com/", bodyBase64: "A".repeat(BIG_CALL_CHARS) };

beforeEach(() => {
    srv.session.mockReset().mockResolvedValue({ token: "t1" });
    srv.call.mockReset().mockResolvedValue({ result: "socket" });
    http.mockReset();
    vi.stubGlobal("fetch", http);
});
afterEach(() => vi.unstubAllGlobals());

describe("a widget's calls", () => {
    it("go over the socket when small and over HTTP when big, with the same request", async () => {
        const s = widgetSession(pkg, "b1");
        expect(await s.srv("storage.get", { key: "k" })).toBe("socket");
        expect(http).not.toHaveBeenCalled();
        http.mockResolvedValue(answer({ result: { status: 200 } }));
        expect(await s.srv("net.fetch", big)).toEqual({ status: 200 });
        expect(srv.call).toHaveBeenCalledTimes(1);
        const [url, init] = http.mock.calls[0];
        expect(url).toBe("http://localhost:1/agentmux/widget/call");
        expect(init.headers).toMatchObject({ "X-AuthKey": "key", "Content-Type": "application/json" });
        expect(JSON.parse(init.body)).toEqual({ token: "t1", method: "net.fetch", params: big });
    });

    it("carry a body of 9 MB whole, and refuse one of 11 MB before it is sent", async () => {
        const host = { pkg: { ...pkg, granted: ["net:https://api.example.com"] }, srv: widgetSession(pkg, "b1").srv } as unknown as BridgeHost;
        const send = (megabytes: number) => handleBridgeRequest(host, { ready: true } as never, "net.fetch", { url: "https://api.example.com/", method: "POST", bodyBase64: Buffer.alloc(megabytes * 1024 * 1024, 7).toString("base64") });
        http.mockResolvedValue(answer({ result: { status: 200 } }));
        expect(await send(9)).toEqual({ result: { status: 200 } });
        expect(Buffer.from(JSON.parse(http.mock.calls[0][1].body).params.bodyBase64, "base64")).toHaveLength(9 * 1024 * 1024);
        expect(await send(11)).toMatchObject({ error: { code: ERR.LIMIT_EXCEEDED, data: { limit: "requestBody" } } });
        expect(http).toHaveBeenCalledTimes(1);
        expect(srv.call).not.toHaveBeenCalled();
    });

    it("carry a text of up to 10 MB whole, whatever its characters", async () => {
        const host = { pkg: { ...pkg, granted: ["net:https://api.example.com"] }, srv: widgetSession(pkg, "b1").srv } as unknown as BridgeHost;
        const send = (body: string) => handleBridgeRequest(host, { ready: true } as never, "net.fetch", { url: "https://api.example.com/", method: "POST", headers: { "x-a": "b" }, body });
        http.mockImplementation(async () => answer({ result: { status: 200 } }));
        // A control character is 6 bytes as JSON, and an é is 2 as UTF-8.
        for (const text of ["\u0001".repeat(10 * 1024 * 1024), "é".repeat(5 * 1024 * 1024)]) {
            http.mockClear();
            expect(await send(text)).toEqual({ result: { status: 200 } });
            const sent: string = http.mock.calls[0][1].body;
            // What srv takes at most (MAX_CALL_BODY in widget_access_handlers.rs).
            expect(sent.length).toBeLessThan(32 * 1024 * 1024);
            const { bodyBase64, ...rest } = JSON.parse(sent).params;
            expect(rest).toEqual({ url: "https://api.example.com/", method: "POST", headers: { "x-a": "b" } });
            expect(Buffer.from(bodyBase64, "base64").equals(Buffer.from(text, "utf8"))).toBe(true);
        }
        http.mockClear();
        expect(await send("\u0001".repeat(10 * 1024 * 1024 + 1))).toMatchObject({ error: { code: ERR.LIMIT_EXCEEDED, data: { limit: "requestBody" } } });
        expect(http).not.toHaveBeenCalled();
    });

    it("leave a small text, and a request that gives both kinds of body, for srv to judge", async () => {
        const s = widgetSession(pkg, "b1");
        await s.srv("net.fetch", { url: "https://api.example.com/", body: "hello" });
        expect(srv.call.mock.calls[0][1].params).toEqual({ url: "https://api.example.com/", body: "hello" });
        http.mockResolvedValue(answer({ result: 1 }));
        const both = { ...big, body: "hello" };
        await s.srv("net.fetch", both);
        expect(JSON.parse(http.mock.calls[0][1].body).params).toEqual(both);
    });

    it("stay under the socket's 5 MB, however the text is written", async () => {
        await widgetSession(pkg, "b1").srv("net.fetch", { url: "https://api.example.com/", body: "\u0001".repeat(BIG_CALL_CHARS - 100) });
        expect(srv.call).toHaveBeenCalledTimes(1);
        expect(JSON.stringify(srv.call.mock.calls[0][1]).length).toBeLessThan(5 * 1024 * 1024 - 1024);
    });

    it("end in an error with a code whatever goes wrong on the way", async () => {
        const s = widgetSession(pkg, "b1");
        http.mockResolvedValueOnce(answer(refusal(1002, "a request body is limited to 10 MB", { limit: "requestBody" }), 413));
        expect(await caught(s.srv("net.fetch", big))).toMatchObject({ code: ERR.LIMIT_EXCEEDED, data: { limit: "requestBody" } });
        http.mockResolvedValueOnce(answer("length limit exceeded", 413));
        expect(await caught(s.srv("net.fetch", big))).toMatchObject({ code: ERR.LIMIT_EXCEEDED, data: { limit: "request" } });
        http.mockRejectedValueOnce(new TypeError("Failed to fetch"));
        expect(await caught(s.srv("net.fetch", big))).toMatchObject({ code: ERR.NETWORK_ERROR });
        http.mockResolvedValueOnce(answer("oops", 500));
        const e = await caught(s.srv("net.fetch", big));
        expect(e).toBeInstanceOf(BridgeError);
        expect(e.code).toBe(ERR.INTERNAL);
    });

    it("open a new session when srv forgot the old one, over HTTP too", async () => {
        const s = widgetSession(pkg, "b1");
        srv.session.mockResolvedValueOnce({ token: "old" });
        http.mockResolvedValueOnce(answer(refusal(1005, "this widget's session ended; reload it"), 410)).mockResolvedValueOnce(answer({ result: 7 }));
        expect(await s.srv("net.fetch", big)).toBe(7);
        expect(http.mock.calls.map(([, init]) => JSON.parse(init.body).token)).toEqual(["old", "t1"]);
    });
});
