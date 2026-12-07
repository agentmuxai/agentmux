// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { findMainTarget, pickMainTarget } from "./session.mjs";

const page = (url, title = "", extra = {}) => ({ type: "page", url, title, webSocketDebuggerUrl: `ws://x/${encodeURIComponent(url)}`, ...extra });

const main = page("http://localhost:5206/", "Tab 1 - AgentMux");
const restoredBrowserPane = page("http://127.0.0.1:46421/", "Some dev server");
const pooled = page("http://localhost:5206/?windowLabel=pool-1&pool=1", "AgentMux");

describe("pickMainTarget", () => {
    it("takes the app's window when a restored loopback Browser pane comes first in the list", () => {
        expect(pickMainTarget([restoredBrowserPane, main])).toBe(main);
    });

    it("still takes the app's window when it comes first", () => {
        expect(pickMainTarget([main, restoredBrowserPane])).toBe(main);
    });

    it("takes the window titled plain AgentMux, before a tab is named", () => {
        const fresh = page("http://localhost:5206/", "AgentMux");
        expect(pickMainTarget([restoredBrowserPane, fresh])).toBe(fresh);
    });

    it("does not take a pooled window, or a page that is not on a loopback address, or a target that is not a page", () => {
        const external = page("https://example.com/", "Tab - AgentMux");
        const worker = page("http://localhost:5206/", "Tab - AgentMux", { type: "service_worker" });
        expect(pickMainTarget([pooled, external, worker])).toBeNull();
    });

    it("tells a Browser pane on localhost from the app by the title, then the Vite port", () => {
        const paneOnLocalhost = page("http://localhost:3000/", "My app");
        expect(pickMainTarget([paneOnLocalhost, main])).toBe(main);
        const untitled = page("http://localhost:5206/", "");
        expect(pickMainTarget([paneOnLocalhost, untitled], { vitePort: 5206 })).toBe(untitled);
    });

    it("prefers localhost, where the dev build's Vite serves it, when nothing else tells them apart", () => {
        const a = page("http://127.0.0.1:46421/", "A");
        const b = page("http://localhost:5206/", "B");
        expect(pickMainTarget([a, b])).toBe(b);
    });

    it("keeps list order on a tie, and the old answer when only one page qualifies", () => {
        const a = page("http://127.0.0.1:1/", "A");
        const b = page("http://127.0.0.1:2/", "B");
        expect(pickMainTarget([a, b])).toBe(a);
        expect(pickMainTarget([pooled, a])).toBe(a);
    });
});

describe("findMainTarget", () => {
    afterEach(() => vi.unstubAllGlobals());

    const serve = (targets) => vi.stubGlobal("fetch", vi.fn(async () => ({ json: async () => targets })));

    it("returns the app's window from the debugging port's target list", async () => {
        serve([restoredBrowserPane, pooled, main]);
        await expect(findMainTarget(9223)).resolves.toBe(main);
    });

    it("says which pages it saw when none is the main window", async () => {
        serve([pooled, restoredBrowserPane].map((t) => ({ ...t, url: t.url.replace("127.0.0.1", "example.org") })));
        await expect(findMainTarget(9223)).rejects.toThrow(/No main-window CDP target found on port 9223[\s\S]*example\.org/);
    });
});
