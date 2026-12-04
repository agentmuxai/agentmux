// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The browser host's AppApi: no host capability, desktop-only calls refused, and
// links opened only when they are web addresses.

import { NO_HOST_CAPS } from "@/util/host-caps";
import { afterEach, describe, expect, it, vi } from "vitest";
import { buildWebApi } from "./web-api";

afterEach(() => vi.restoreAllMocks());

describe("the browser host's AppApi", () => {
    it("reports every host capability off, so the UI hides what needs one", () => {
        const caps = buildWebApi().getHostCaps();
        expect(caps).toEqual(NO_HOST_CAPS);
        expect(Object.values(caps).every((v) => v === false)).toBe(true);
    });

    it("refuses what only a desktop host can do, naming it", async () => {
        const api = buildWebApi();
        await expect(api.openNewWindow()).rejects.toThrow("A new window isn't available in the browser");
        await expect(api.windows.getRect("main")).rejects.toThrow("windows.getRect isn't available in the browser");
        await expect(api.approvals.decideSsh("a", true, "", false)).rejects.toThrow(
            "approvals.decideSsh isn't available in the browser"
        );
        await expect(api.restartBackend()).rejects.toThrow("Restarting the backend isn't available in the browser");
    });

    it("leaves the optional host members out, so the UI's presence checks find no desktop host", () => {
        const { approvals, browserPanes } = buildWebApi();
        expect(typeof approvals.decideDesktop).toBe("undefined");
        expect(approvals.vault).toBeUndefined();
        expect(approvals.attestOperator).toBeUndefined();
        expect(browserPanes.autocomplete).toBeUndefined();
    });

    it("holds no srv key: the proxy in front of srv adds it", () => {
        expect(buildWebApi().getAuthKey()).toBe("");
    });

    it("opens http and https addresses in a new tab without an opener", async () => {
        const open = vi.spyOn(window, "open").mockReturnValue(null);
        await buildWebApi().openExternalChecked("https://example.com/a?b=1");
        expect(open).toHaveBeenCalledWith("https://example.com/a?b=1", "_blank", "noopener,noreferrer");
    });

    it("refuses an address that is not a web address instead of opening it", async () => {
        const open = vi.spyOn(window, "open").mockReturnValue(null);
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const api = buildWebApi();
        await expect(api.openExternalChecked("javascript:alert(1)")).rejects.toThrow("not a web address");
        api.openExternal("vscode://file/x");
        expect(open).not.toHaveBeenCalled();
        expect(warn).toHaveBeenCalled();
    });

    it("names the OS the browser runs on the way process.platform does", () => {
        const ua = vi.spyOn(window.navigator, "userAgent", "get");
        ua.mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");
        expect(buildWebApi().getPlatform()).toBe("darwin");
        ua.mockReturnValue("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
        expect(buildWebApi().getPlatform()).toBe("win32");
        ua.mockReturnValue("Mozilla/5.0 (X11; Linux x86_64)");
        expect(buildWebApi().getPlatform()).toBe("linux");
    });
});

describe("signing out of this browser", () => {
    const stubLocation = () => {
        const replace = vi.fn();
        const real = window.location;
        Object.defineProperty(window, "location", { configurable: true, value: { ...real, replace } });
        return { replace, restore: () => Object.defineProperty(window, "location", { configurable: true, value: real }) };
    };

    it("ends only this browser's session with its token, forgets the token and goes to the sign-in page", async () => {
        window.sessionStorage.setItem("amx-session", "tab-token");
        const fetchMock = vi.fn().mockResolvedValue({ ok: true });
        vi.stubGlobal("fetch", fetchMock);
        const loc = stubLocation();
        try {
            await buildWebApi().signOutThisBrowser?.();
            expect(fetchMock).toHaveBeenCalledWith("/auth/signout", {
                method: "POST",
                headers: { "X-AM-Session": "tab-token" },
                credentials: "same-origin",
            });
            expect(window.sessionStorage.getItem("amx-session")).toBeNull();
            expect(loc.replace).toHaveBeenCalledWith("/auth/enter");
        } finally {
            loc.restore();
            vi.unstubAllGlobals();
        }
    });

    it("keeps the token and says so when srv did not end the session", async () => {
        window.sessionStorage.setItem("amx-session", "tab-token");
        vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: false }));
        const loc = stubLocation();
        try {
            await expect(buildWebApi().signOutThisBrowser?.()).rejects.toThrow("not ended");
            expect(window.sessionStorage.getItem("amx-session")).toBe("tab-token");
            expect(loc.replace).not.toHaveBeenCalled();
        } finally {
            loc.restore();
            vi.unstubAllGlobals();
            window.sessionStorage.clear();
        }
    });
});

describe("signing out of every browser", () => {
    const stubLocation = () => {
        const replace = vi.fn();
        const real = window.location;
        Object.defineProperty(window, "location", { configurable: true, value: { ...real, replace } });
        return { replace, restore: () => Object.defineProperty(window, "location", { configurable: true, value: real }) };
    };

    it("asks srv to end every session with this tab's token, forgets the token and goes to the sign-in page", async () => {
        window.sessionStorage.setItem("amx-session", "tab-token");
        const fetchMock = vi.fn().mockResolvedValue({ ok: true });
        vi.stubGlobal("fetch", fetchMock);
        const loc = stubLocation();
        try {
            await buildWebApi().signOutEverywhere?.();
            expect(fetchMock).toHaveBeenCalledWith("/auth/signout-all", {
                method: "POST",
                headers: { "X-AM-Session": "tab-token" },
                credentials: "same-origin",
            });
            expect(window.sessionStorage.getItem("amx-session")).toBeNull();
            expect(loc.replace).toHaveBeenCalledWith("/auth/enter");
        } finally {
            loc.restore();
            vi.unstubAllGlobals();
        }
    });

    it("keeps the token and says so when srv did not end the sessions", async () => {
        window.sessionStorage.setItem("amx-session", "tab-token");
        vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ok: false }));
        const loc = stubLocation();
        try {
            await expect(buildWebApi().signOutEverywhere?.()).rejects.toThrow("not ended");
            expect(window.sessionStorage.getItem("amx-session")).toBe("tab-token");
            expect(loc.replace).not.toHaveBeenCalled();
        } finally {
            loc.restore();
            vi.unstubAllGlobals();
            window.sessionStorage.clear();
        }
    });
});

describe("the person's own requests from a signed-in tab", () => {
    const answers = (status: number, body: unknown) =>
        vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(JSON.stringify(body), { status }));

    it("sends the version panel's click to the person route with the tab's token and the cookie", async () => {
        window.sessionStorage.setItem("amx-session", "tab-token");
        const fetched = answers(200, { ok: true, data: { state: "available", current: "0.60.54" } });
        const data = await buildWebApi().approvals.appUpdate!("restart", true);
        expect(data).toEqual({ state: "available", current: "0.60.54" });
        const [path, init] = fetched.mock.calls[0];
        expect(path).toBe("/api/v1/person/app_update");
        expect(init?.method).toBe("POST");
        expect(init?.credentials).toBe("same-origin");
        expect((init?.headers as Record<string, string>)["X-AM-Session"]).toBe("tab-token");
        expect(JSON.parse(String(init?.body))).toEqual({ action: "restart", now: true });
        window.sessionStorage.clear();
    });

    it("sends the answer to an agent's upgrade request the same way", async () => {
        window.sessionStorage.setItem("amx-session", "tab-token");
        const fetched = answers(200, { ok: true });
        await buildWebApi().approvals.decideUpgrade!("r1", "0.60.55", true);
        const [path, init] = fetched.mock.calls[0];
        expect(path).toBe("/api/v1/person/upgrade_request");
        expect(JSON.parse(String(init?.body))).toEqual({ id: "r1", version: "0.60.55", accept: true });
        window.sessionStorage.clear();
    });

    it("throws srv's own words when it refuses, and a plain line when it says none", async () => {
        const api = buildWebApi();
        answers(409, { ok: false, error: "download the new version first" });
        await expect(api.approvals.appUpdate!("restart")).rejects.toThrow("download the new version first");
        answers(401, { error: 401 });
        await expect(api.approvals.appUpdate!("cancel")).rejects.toThrow("srv did not accept the request");
        vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response("not json", { status: 502 }));
        await expect(api.approvals.decideUpgrade!("r1", "0.60.55", false)).rejects.toThrow("srv did not accept the request");
    });
});
