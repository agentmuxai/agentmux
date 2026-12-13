// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Sign-in test mode's small rules: which agent a login is for, and which harnesses start in their code-entry mode. */

import { beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ setting: { value: undefined as unknown }, openPane: vi.fn() }));

vi.mock("@/app/store/global", () => ({ getSettingsKeyAtom: () => () => hub.setting.value }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AuthOpenPaneCommand: hub.openPane } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: { id: "tab" } }));

import { agentOfLogin, openInAgentPane, signInTestMode, testModeLoginArgs } from "./test-mode-login";

beforeEach(() => {
    hub.setting.value = undefined;
    hub.openPane.mockReset();
});

describe("sign-in test mode", () => {
    it("is off unless the setting is exactly true", () => {
        expect(signInTestMode()).toBe(false);
        hub.setting.value = "true";
        expect(signInTestMode()).toBe(false);
        hub.setting.value = true;
        expect(signInTestMode()).toBe(true);
    });

    it("names the agent from the launch environment, and none when there is none", () => {
        expect(agentOfLogin({ AGENTMUX_AGENT_ID: " korp " })).toBe("korp");
        expect(agentOfLogin({ AGENTMUX_AGENT_ID: "  " })).toBeUndefined();
        expect(agentOfLogin({ CLAUDE_CONFIG_DIR: "/x" })).toBeUndefined();
    });

    it("starts Codex in its code-entry mode once, and leaves every other harness's arguments alone", () => {
        expect(testModeLoginArgs("codex", ["login"])).toEqual(["login", "--device-auth"]);
        expect(testModeLoginArgs("codex", ["login", "--device-auth"])).toEqual(["login", "--device-auth"]);
        expect(testModeLoginArgs("claude", ["auth", "login"])).toEqual(["auth", "login"]);
        expect(testModeLoginArgs("grok", ["login", "--device-auth"])).toEqual(["login", "--device-auth"]);
    });

    it("asks srv to open the page for the agent", async () => {
        hub.openPane.mockResolvedValue({ pane: "b1" });
        await openInAgentPane("korp", "https://example.com/login");
        expect(hub.openPane).toHaveBeenCalledExactlyOnceWith({ id: "tab" }, { agentId: "korp", url: "https://example.com/login" });
    });
});
