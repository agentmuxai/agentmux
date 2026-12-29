// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, type Accessor } from "solid-js";
import { describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/mps", () => ({ muxEventSubscribe: () => () => {} }));
vi.mock("@/app/store/mps-events", () => ({ WpsEvent: { MuxObjUpdate: "waveobj:update" } }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://localhost" }));
vi.mock("@/util/fetchutil", () => ({ fetch: () => new Promise(() => {}) }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ getAuthKey: () => "k" }) }));
vi.mock("@/store/global", () => ({ atoms: {}, getApi: () => ({}) }));
vi.mock("@/app/store/launcher-event-store", () => ({ reconcileKnownEntriesFromSnapshot: () => {} }));
vi.mock("@/util/launcher-events", () => ({ launcherEventsActive: () => true }));
vi.mock("@/store/services", () => ({ ObjectService: {} }));
vi.mock("@/app/store/user-workspace", () => ({ renameWorkspace: () => Promise.resolve(), workspaceName: () => "" }));
vi.mock("@/app/store/flash-notifications", () => ({ pushNotification: () => {} }));

describe("useLiveEntries, in a panel left open", () => {
    it("still drops a window deleted after the object cache has swept", async () => {
        vi.useFakeTimers();
        const MOS = await import("@/store/mos");
        const { useLiveEntries } = await import("./instance-panel-state");
        const entries = [{ label: "window-a", windowId: "w-a" }];
        MOS.updateMuxObject({
            updatetype: "update",
            otype: "window",
            oid: "w-a",
            obj: { otype: "window", oid: "w-a", version: 1, meta: {} },
        } as any);

        let live!: Accessor<unknown[]>;
        createRoot(() => {
            live = useLiveEntries(() => entries, (e) => e.windowId);
        });
        expect(live()).toHaveLength(1);

        vi.advanceTimersByTime(70_000);
        MOS.updateMuxObject({ updatetype: "delete", otype: "window", oid: "w-a" } as any);

        expect(live()).toHaveLength(0);
        vi.useRealTimers();
    });
});
