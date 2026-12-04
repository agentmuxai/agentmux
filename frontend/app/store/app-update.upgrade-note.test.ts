// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which servers keep a note of the upgrade a tab started (`hostAction`): the ones whose capability table says the person updates them.
import { beforeEach, describe, expect, it, vi } from "vitest";

const relay = vi.fn();
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { appUpdate: relay } }) }));
vi.mock("@/app/store/headless-upgrade", () => ({ noteUpgradeStarted: vi.fn(), clearUpgradeStarted: vi.fn() }));

import { cancelUpgrade, upgradeAndRestart } from "./app-update";
import { clearUpgradeStarted, noteUpgradeStarted } from "@/app/store/headless-upgrade";
import { onSrvInfo, UI_VERSION } from "./srv-info";

const STATUS = { state: "available", current: "0.60.55", latest: "0.60.56", install: "headless-user", can_download: true, checked_ms: 1 };

describe("the note of an upgrade this tab started", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        relay.mockResolvedValue(STATUS);
    });

    it("is kept when the person updates this server, and forgotten when they cancel", async () => {
        onSrvInfo({ version: UI_VERSION, serverKind: "headless", caps: { "update.who": "person" } });
        await upgradeAndRestart(false);
        expect(noteUpgradeStarted).toHaveBeenCalledWith("0.60.56");
        await cancelUpgrade();
        expect(clearUpgradeStarted).toHaveBeenCalledTimes(1);
    });

    it("is not kept for a desktop or a workspace, nor before the server has said what it offers", async () => {
        for (const caps of [{ "update.who": "app" }, { "update.who": "cloud" }, undefined]) {
            onSrvInfo({ version: UI_VERSION, serverKind: "desktop", caps });
            await upgradeAndRestart(false);
            await cancelUpgrade();
        }
        expect(noteUpgradeStarted).not.toHaveBeenCalled();
        expect(clearUpgradeStarted).not.toHaveBeenCalled();
    });
});
