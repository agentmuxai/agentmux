// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The window's workspace keeps being followed after the cache sweep. Only the workspace a window starts with is
 * pinned at startup; after a workspace switch it shows another one, which the sweep used to drop after an idle
 * spell. The next update then went to a new entry nothing listened to: the committed tab stopped moving (#52121).
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/mps", () => ({ muxEventSubscribe: () => () => {} }));
vi.mock("@/app/store/mps-events", () => ({ WpsEvent: { MuxObjUpdate: "waveobj:update" } }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://localhost" }));
vi.mock("@/util/fetchutil", () => ({ fetch: () => new Promise(() => {}) }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ getAuthKey: () => "k" }) }));

async function load() {
    const MOS = await import("./mos");
    const identity = await import("./window-identity");
    const push = (otype: string, oid: string, version: number, rest: Record<string, unknown>) =>
        MOS.updateMuxObject({ updatetype: "update", otype, oid, obj: { otype, oid, version, ...rest } } as any);
    const workspace = (oid: string, version: number, activetabid: string) =>
        push("workspace", oid, version, { activetabid, tabids: ["t1", "t2"] });
    identity.setWindowId("w1");
    return { identity, push, workspace };
}

describe("the window's workspace after a cache sweep", () => {
    beforeEach(() => {
        vi.resetModules();
        vi.useFakeTimers();
    });
    afterEach(() => {
        vi.useRealTimers();
    });

    it("still moves the committed tab", async () => {
        const { identity, push, workspace } = await load();
        push("window", "w1", 1, { workspaceid: "ws-switched-to" });
        workspace("ws-switched-to", 1, "t1");
        expect(identity.activeTabId()).toBe("t1");

        vi.advanceTimersByTime(60_000);
        workspace("ws-switched-to", 2, "t2");

        expect(identity.activeTabId()).toBe("t2");
    });

    it("still follows the window to another workspace", async () => {
        const { identity, push, workspace } = await load();
        push("window", "w1", 1, { workspaceid: "ws-a" });
        workspace("ws-a", 1, "t1");
        expect(identity.activeTabId()).toBe("t1");

        vi.advanceTimersByTime(60_000);
        push("window", "w1", 2, { workspaceid: "ws-b" });
        workspace("ws-b", 1, "t2");

        expect(identity.activeTabId()).toBe("t2");
    });
});
