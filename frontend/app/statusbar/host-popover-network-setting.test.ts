// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ lanError: null as string | null, setConfig: vi.fn(async (_c: unknown, _d: Record<string, unknown>) => {}) }));
vi.mock("@/store/global", () => ({
    getApi: () => ({}),
    setLanDiscoveryErrorAtom: (v: string | null) => void (h.lanError = v),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { SetConfigCommand: h.setConfig } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/util/file-manager-label", () => ({ revealInFileManagerLabel: () => "" }));
vi.mock("@/app/view/accounts/muxbus-session", () => ({ isMuxBusSessionOk: () => true, muxbusNeedsSignInAgain: () => false }));

import { publishError, setNetworkSetting, setPublishError } from "./host-popover-state";

beforeEach(() => {
    h.lanError = null;
    h.setConfig.mockReset();
    h.setConfig.mockResolvedValue(undefined);
    setPublishError(null);
});

describe("setNetworkSetting", () => {
    it("sends the one setting it was given", async () => {
        await setNetworkSetting("cloud:publishpresence", false);
        expect(h.setConfig).toHaveBeenCalledWith({}, { "cloud:publishpresence": false });
    });

    it("clears a standing LAN error for the LAN switch, and shows its failure there", async () => {
        h.lanError = "firewall said no";
        await setNetworkSetting("network:lan_discovery", true);
        expect(h.lanError).toBeNull();
        h.setConfig.mockRejectedValueOnce(new Error("boom"));
        await setNetworkSetting("network:lan_discovery", true);
        expect(h.lanError).toContain("Failed to update setting");
        expect(publishError()).toBeNull();
    });

    it("leaves the LAN error alone for the publish switch, and shows its failure under itself", async () => {
        h.lanError = "firewall said no";
        await setNetworkSetting("cloud:publishpresence", true);
        expect(h.lanError).toBe("firewall said no");
        h.setConfig.mockRejectedValueOnce(new Error("boom"));
        await setNetworkSetting("cloud:publishpresence", false);
        expect(publishError()).toContain("Failed to update setting");
        expect(h.lanError).toBe("firewall said no");
        await setNetworkSetting("cloud:publishpresence", true);
        expect(publishError()).toBeNull();
    });
});
