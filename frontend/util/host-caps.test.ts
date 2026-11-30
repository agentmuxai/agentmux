// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";

import { CEF_HOST_CAPS, hostHas, hostSurface, NO_HOST_CAPS } from "@/util/host-caps";
import { makeTestHostApi } from "@/app/host/test-host";

const realApi = window.api;
afterEach(() => {
    window.api = realApi;
});

describe("host capabilities", () => {
    it("CEF and no-caps hosts list the same capabilities", () => {
        expect(Object.keys(NO_HOST_CAPS).sort()).toEqual(Object.keys(CEF_HOST_CAPS).sort());
        // Every capability but one: a streamed Browser pane is what a browser tab gets from a server, never the desktop.
        const desktop = Object.entries(CEF_HOST_CAPS).filter(([name]) => name !== "streamedBrowserPane");
        expect(desktop.every(([, on]) => on)).toBe(true);
        expect(CEF_HOST_CAPS.streamedBrowserPane).toBe(false);
        expect(Object.values(NO_HOST_CAPS).some(Boolean)).toBe(false);
    });

    it("hostHas reads the current host's capabilities", () => {
        window.api = makeTestHostApi({}, { autostart: true });
        expect(hostHas("autostart")).toBe(true);
        expect(hostHas("multiWindow")).toBe(false);
    });

    it("the test host's listen resolves to an unsubscribe function, like a real host's", async () => {
        const unlisten = await makeTestHostApi().listen("any-event", () => {});
        expect(typeof unlisten).toBe("function");
        expect(() => unlisten()).not.toThrow();
    });

    it("the test host's method groups resolve, so callers' .catch chains work", async () => {
        const api = makeTestHostApi();
        await expect(api.approvals.decideCredential("a1", true).catch(() => "caught")).resolves.toBeUndefined();
        await expect(api.windows.maximize("main")).resolves.toBeUndefined();
        await expect(api.browserPanes.reload("b1")).resolves.toBeUndefined();
    });

    it("the test host no-ops anything not overridden", async () => {
        const api = makeTestHostApi({ getPlatform: () => "linux" });
        expect(api.getPlatform()).toBe("linux");
        expect(api.getHostCaps()).toEqual(NO_HOST_CAPS);
        await expect(Promise.resolve(api.openNewWindow())).resolves.toBeUndefined();
    });
});

describe("the surface this app runs on (deep links R18)", () => {
    it("is the desktop under the CEF host and AgentMux Web under a host with no capabilities", () => {
        window.api = makeTestHostApi({}, { ...CEF_HOST_CAPS });
        expect(hostSurface()).toBe("desktop");
        window.api = makeTestHostApi({}, { ...NO_HOST_CAPS, streamedBrowserPane: true });
        expect(hostSurface()).toBe("web");
    });
});
