// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ getWindowKey: undefined as undefined | (() => Promise<string | null>) }));
vi.mock("@/util/app-api", () => ({ getApi: () => api }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://127.0.0.1:9" }));

import { windowSocketTicket } from "./ws-ticket";

const reply = (body: unknown, ok = true) => ({ ok, json: async () => body }) as Response;

beforeEach(() => {
    vi.useFakeTimers();
    api.getWindowKey = undefined;
});

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

describe("windowSocketTicket", () => {
    it("shows srv's service route the window credential in a header and gives back the ticket", async () => {
        api.getWindowKey = async () => "the-window-key";
        const fetchMock = vi.fn(async () => reply({ success: true, data: { ticket: "t-1" } }));
        vi.stubGlobal("fetch", fetchMock);
        expect(await windowSocketTicket()).toBe("t-1");
        const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
        expect(url).toBe("http://127.0.0.1:9/agentmux/service");
        expect((init.headers as Record<string, string>)["X-AuthKey"]).toBe("the-window-key");
        expect(JSON.parse(init.body as string)).toMatchObject({ service: "window_credential", method: "IssueWsTicket" });
    });

    it("gives null, and asks srv nothing, where the window has no credential to ask the host for", async () => {
        const fetchMock = vi.fn();
        vi.stubGlobal("fetch", fetchMock);
        expect(await windowSocketTicket()).toBeNull();
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("asks the host again for a credential srv has not answered it with yet, then gives up", async () => {
        const asks = vi.fn(async () => null as string | null);
        api.getWindowKey = asks;
        const fetchMock = vi.fn();
        vi.stubGlobal("fetch", fetchMock);
        const pending = windowSocketTicket();
        await vi.runAllTimersAsync();
        expect(await pending).toBeNull();
        expect(asks).toHaveBeenCalledTimes(3);
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("takes a credential that comes on a later ask", async () => {
        const asks = vi.fn(async () => (asks.mock.calls.length < 2 ? null : "late-key"));
        api.getWindowKey = asks;
        vi.stubGlobal("fetch", vi.fn(async () => reply({ success: true, data: { ticket: "t-2" } })));
        const pending = windowSocketTicket();
        await vi.runAllTimersAsync();
        expect(await pending).toBe("t-2");
    });

    it("gives the request a limit, so a srv that does not answer cannot hold a connect", async () => {
        api.getWindowKey = async () => "k";
        const fetchMock = vi.fn(async () => reply({ success: true, data: { ticket: "t" } }));
        vi.stubGlobal("fetch", fetchMock);
        await windowSocketTicket();
        const init = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
        expect(init[1].signal).toBeInstanceOf(AbortSignal);
    });

    it("gives null for a refusal, a failed call or an answer with no ticket", async () => {
        api.getWindowKey = async () => "k";
        for (const answer of [reply({}, false), reply({ success: false, error: "no" }), reply({ success: true, data: {} }), reply({ success: true, data: { ticket: "" } })]) {
            vi.stubGlobal("fetch", vi.fn(async () => answer));
            expect(await windowSocketTicket()).toBeNull();
        }
        vi.stubGlobal("fetch", vi.fn(async () => { throw new Error("offline"); }));
        expect(await windowSocketTicket()).toBeNull();
    });
});
