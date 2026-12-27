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

    it("answers that no pane captures the camera or asks for it: no pane's page runs here", async () => {
        await expect(buildWebApi().browserPanes.mediaCaptures()).resolves.toEqual([]);
        await expect(buildWebApi().browserPanes.mediaQuestions()).resolves.toEqual([]);
    });

    it("says it can't show a file in its folder, rather than reporting it done", async () => {
        await expect(buildWebApi().revealInFileExplorer("/w/a.txt")).rejects.toThrow(
            "Showing a file in its folder isn't available in the browser"
        );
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

describe("the window a provider login opens at the click", () => {
    /** A BroadcastChannel that reaches every other channel of the same name, as a browser's does. */
    class FakeChannel {
        static all: FakeChannel[] = [];
        onmessage: ((e: MessageEvent) => void) | null = null;
        closed = false;
        constructor(readonly name: string) {
            FakeChannel.all.push(this);
        }
        postMessage(data: unknown) {
            for (const c of FakeChannel.all) if (c !== this && c.name === this.name && !c.closed) c.onmessage?.({ data } as MessageEvent);
        }
        close() {
            this.closed = true;
        }
    }

    /** The waiting page's side: a channel of the name `window.open` was given, which says it is ready. */
    function waitingPage(opened: string) {
        const id = new URL(opened, "http://x.test").searchParams.get("c");
        const page = new FakeChannel(`agentmux-login-window-${id}`);
        const heard: unknown[] = [];
        page.onmessage = (e) => heard.push(e.data);
        return { page, heard, up: () => page.postMessage({ type: "ready" }) };
    }

    function opening(handle: unknown) {
        FakeChannel.all = [];
        vi.stubGlobal("BroadcastChannel", FakeChannel);
        return vi.spyOn(window, "open").mockReturnValue(handle as Window | null);
    }

    afterEach(() => vi.unstubAllGlobals());

    it("opens the waiting page, never an empty window, that AgentMux's own Browser would leave blank", () => {
        const open = opening(null);
        expect(buildWebApi().reserveExternalWindow()).not.toBeNull();
        const [url, target] = open.mock.calls[0];
        expect(String(url)).toMatch(/^\/login-wait\.html\?c=[a-z0-9]+$/);
        expect(target).toBe("_blank");
    });

    it("sends the URL to the page once it is up, though the browser gave it no handle", () => {
        const open = opening(null);
        const win = buildWebApi().reserveExternalWindow()!;
        const { heard, up } = waitingPage(String(open.mock.calls[0][0]));
        up();
        win.navigate("https://claude.ai/oauth/authorize?x=1");
        expect(heard).toEqual([{ type: "go", url: "https://claude.ai/oauth/authorize?x=1" }]);
    });

    it("holds a URL that arrives before the page is up, and sends it when the page says it is", () => {
        const open = opening({ close: vi.fn() });
        const win = buildWebApi().reserveExternalWindow()!;
        const { heard, up } = waitingPage(String(open.mock.calls[0][0]));
        win.navigate("https://example.com/login");
        expect(heard).toEqual([]);
        up();
        expect(heard).toEqual([{ type: "go", url: "https://example.com/login" }]);
    });

    it("holds a URL that arrives before the page is up when the browser gave no handle", () => {
        const open = opening(null);
        const win = buildWebApi().reserveExternalWindow()!;
        const { heard, up } = waitingPage(String(open.mock.calls[0][0]));
        win.navigate("https://example.com/login");
        expect(heard).toEqual([]);
        up();
        expect(heard).toEqual([{ type: "go", url: "https://example.com/login" }]);
    });

    it("refuses when the browser blocked the window and the page never came up, so the login shows its link", async () => {
        vi.useFakeTimers();
        try {
            opening(null);
            const win = buildWebApi().reserveExternalWindow()!;
            vi.advanceTimersByTime(5000);
            const lost = expect(Promise.resolve(win.navigate("https://example.com/login"))).rejects.toThrow("did not open");
            await vi.advanceTimersByTimeAsync(0);
            await lost;
        } finally {
            vi.useRealTimers();
        }
    });

    it("fails a URL that came early when the page then never comes up and there is no handle", async () => {
        vi.useFakeTimers();
        try {
            opening(null);
            const win = buildWebApi().reserveExternalWindow()!;
            vi.advanceTimersByTime(1000);
            const shown = vi.fn();
            const failed = vi.fn();
            void Promise.resolve(win.navigate("https://example.com/login")).then(shown, failed);
            await vi.advanceTimersByTimeAsync(3999);
            expect([shown.mock.calls.length, failed.mock.calls.length]).toEqual([0, 0]);
            await vi.advanceTimersByTimeAsync(1);
            expect([shown.mock.calls.length, failed.mock.calls.length]).toEqual([0, 1]);
            expect(String(failed.mock.calls[0][0])).toContain("did not open");
        } finally {
            vi.useRealTimers();
        }
    });

    it("says a URL was shown once a page with no handle has come up", async () => {
        const open = opening(null);
        const win = buildWebApi().reserveExternalWindow()!;
        const { up } = waitingPage(String(open.mock.calls[0][0]));
        const shown = vi.fn();
        const held = Promise.resolve(win.navigate("https://example.com/login")).then(shown);
        await Promise.resolve();
        expect(shown).not.toHaveBeenCalled();
        up();
        await held;
        expect(shown).toHaveBeenCalledTimes(1);
    });

    it("sends only web addresses", () => {
        const open = opening({ close: vi.fn() });
        const win = buildWebApi().reserveExternalWindow()!;
        const { heard, up } = waitingPage(String(open.mock.calls[0][0]));
        up();
        expect(() => win.navigate("javascript:alert(1)")).toThrow("not a web address");
        expect(heard).toEqual([]);
    });

    it("tells the page to close when the URL never came", () => {
        const close = vi.fn();
        const open = opening({ close });
        const win = buildWebApi().reserveExternalWindow()!;
        const { heard } = waitingPage(String(open.mock.calls[0][0]));
        win.close();
        expect(heard).toEqual([{ type: "close" }]);
        expect(close).toHaveBeenCalled();
    });

    it("is none where the browser has no BroadcastChannel", () => {
        vi.stubGlobal("BroadcastChannel", undefined);
        const open = vi.spyOn(window, "open");
        expect(buildWebApi().reserveExternalWindow()).toBeNull();
        expect(open).not.toHaveBeenCalled();
    });
});
