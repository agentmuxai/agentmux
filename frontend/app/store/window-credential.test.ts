// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
    getWindowKey: undefined as undefined | (() => Promise<string | null>),
    getAuthKey: () => "the-instance-key",
    getSessionToken: undefined as undefined | (() => string),
}));
vi.mock("@/util/app-api", () => ({ getApi: () => api }));

import { fetchService, forgetWindowKey, WindowCredentialMissingError } from "./window-credential";

const answer = (status: number) => ({ ok: status < 400, status }) as Response;
const keyOf = (call: unknown[]) => ((call[1] as RequestInit).headers as Record<string, string>)["X-AuthKey"];

beforeEach(() => {
    vi.useFakeTimers();
    api.getWindowKey = undefined;
    forgetWindowKey();
});

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

describe("fetchService", () => {
    it("shows srv's service route the window credential, not the instance key", async () => {
        api.getWindowKey = async () => "the-window-key";
        const fetchMock = vi.fn(async () => answer(200));
        vi.stubGlobal("fetch", fetchMock);
        await fetchService("http://127.0.0.1:9/agentmux/service", { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
        const [, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
        expect(init.headers).toEqual({ "Content-Type": "application/json", "X-AuthKey": "the-window-key" });
        expect(init.body).toBe("{}");
    });

    it("keeps the credential, so the host is asked once for many calls", async () => {
        const asks = vi.fn(async () => "the-window-key");
        api.getWindowKey = asks;
        vi.stubGlobal("fetch", vi.fn(async () => answer(200)));
        for (let i = 0; i < 5; i++) await fetchService("http://127.0.0.1:9/agentmux/service");
        expect(asks).toHaveBeenCalledTimes(1);
    });

    it("a page with no host to give it a credential sends what authHeaders gives it", async () => {
        const fetchMock = vi.fn(async () => answer(200));
        vi.stubGlobal("fetch", fetchMock);
        await fetchService("http://127.0.0.1:9/agentmux/service");
        expect(keyOf(fetchMock.mock.calls[0])).toBe("the-instance-key");
    });

    it("never sends the instance key from a window whose host has no credential to give: the call is refused here", async () => {
        api.getWindowKey = async () => null;
        const fetchMock = vi.fn(async () => answer(200));
        vi.stubGlobal("fetch", fetchMock);
        const refused = fetchService("http://127.0.0.1:9/agentmux/service").catch((e) => e);
        await vi.runAllTimersAsync();
        expect(await refused).toBeInstanceOf(WindowCredentialMissingError);
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("does not make every call wait for a credential the host has none to give", async () => {
        const asks = vi.fn(async () => null as string | null);
        api.getWindowKey = asks;
        vi.stubGlobal("fetch", vi.fn(async () => answer(200)));
        const first = fetchService("http://127.0.0.1:9/agentmux/service").catch(() => null);
        await vi.runAllTimersAsync();
        await first;
        expect(asks).toHaveBeenCalledTimes(3);
        await fetchService("http://127.0.0.1:9/agentmux/service").catch(() => null);
        expect(asks).toHaveBeenCalledTimes(3);
        await vi.advanceTimersByTimeAsync(1500);
        const later = fetchService("http://127.0.0.1:9/agentmux/service").catch(() => null);
        await vi.runAllTimersAsync();
        await later;
        expect(asks).toHaveBeenCalledTimes(6);
    });

    it("asks the host again when srv refuses the credential, and sends once more with a new one", async () => {
        const held = ["old-key", "new-key"];
        api.getWindowKey = async () => held.shift() ?? "new-key";
        const fetchMock = vi.fn(async (_url: string, init: RequestInit) => answer((init.headers as Record<string, string>)["X-AuthKey"] === "new-key" ? 200 : 401));
        vi.stubGlobal("fetch", fetchMock);
        const resp = await fetchService("http://127.0.0.1:9/agentmux/service");
        expect(resp.status).toBe(200);
        expect(fetchMock.mock.calls.map(keyOf)).toEqual(["old-key", "new-key"]);
    });

    it("gives the refusal back when the host has no other credential to try", async () => {
        api.getWindowKey = async () => "the-window-key";
        const fetchMock = vi.fn(async () => answer(401));
        vi.stubGlobal("fetch", fetchMock);
        expect((await fetchService("http://127.0.0.1:9/agentmux/service")).status).toBe(401);
        expect(fetchMock).toHaveBeenCalledTimes(1);
    });
});
