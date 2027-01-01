// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A "restarting" download state from the previous server connection is dropped once a fresh connection answers, so the
// update chip cannot stay on "Restarting…" when the status request to the new server fails.
import { describe, expect, it } from "vitest";
import { acceptAppUpdate, appUpdate, clearStaleRestarting, type AppUpdateStatus } from "./app-update";

const AVAILABLE: AppUpdateStatus = {
    state: "available",
    current: "0.60.88",
    latest: "0.60.89",
    url: "https://github.com/agentmuxai/agentmux/releases/tag/v0.60.89",
    checked_ms: 1,
    install: "headless-user",
    can_download: true,
};
const restarting = {
    ...AVAILABLE,
    download: { version: "0.60.89", state: "restarting", received: 0, total: 0, waiting_for: 0, stopping: [] },
} as AppUpdateStatus;

describe("clearing a stale restarting status on a fresh connection", () => {
    it("drops the restarting state, and leaves any other state alone", () => {
        acceptAppUpdate(restarting);
        clearStaleRestarting();
        expect(appUpdate()).toBeNull();

        const ready = { ...AVAILABLE, download: { ...restarting.download, state: "ready" } } as AppUpdateStatus;
        acceptAppUpdate(ready);
        clearStaleRestarting();
        expect(appUpdate()).toEqual(ready);
    });
});
