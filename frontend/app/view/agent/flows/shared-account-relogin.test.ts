// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const linkedAccountFor = vi.fn();
const listAll = vi.fn();

vi.mock("./login-and-confirm", () => ({ linkedAccountFor: (...a: unknown[]) => linkedAccountFor(...a) }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListAllAgentIdentitiesCommand: (...a: unknown[]) => listAll(...a) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { accountToReconnect } from "./shared-account-relogin";

const copilot = { id: "copilot", authConfigDirEnvVar: "COPILOT_HOME" };
const claude = { id: "claude", authConfigDirEnvVar: "CLAUDE_CONFIG_DIR" };

describe("accountToReconnect", () => {
    beforeEach(() => {
        linkedAccountFor.mockReset();
        listAll.mockReset();
    });

    it("has nothing to refresh for an agent with no linked account", async () => {
        linkedAccountFor.mockResolvedValue(undefined);
        expect(await accountToReconnect("janji", copilot)).toBeUndefined();
        expect(listAll).not.toHaveBeenCalled();
    });

    it("refreshes a Copilot account only this agent uses, in place", async () => {
        linkedAccountFor.mockResolvedValue("acc-1");
        listAll.mockResolvedValue([{ agent_id: "janji", account_id: "acc-1", provider: "copilot" }]);
        expect(await accountToReconnect("janji", copilot)).toBe("acc-1");
    });

    it("mints an account of its own for a Copilot account another agent uses", async () => {
        linkedAccountFor.mockResolvedValue("acc-1");
        listAll.mockResolvedValue([
            { agent_id: "janji", account_id: "acc-1", provider: "copilot" },
            { agent_id: "geegee", account_id: "acc-1", provider: "copilot" },
        ]);
        expect(await accountToReconnect("geegee", copilot)).toBeUndefined();
    });

    it("mints an account of its own when it cannot tell who else uses it", async () => {
        linkedAccountFor.mockResolvedValue("acc-1");
        listAll.mockRejectedValue(new Error("offline"));
        expect(await accountToReconnect("geegee", copilot)).toBeUndefined();
    });

    it("leaves a provider whose sign-in is a file in its folder as it was", async () => {
        linkedAccountFor.mockResolvedValue("acc-2");
        listAll.mockResolvedValue([
            { agent_id: "a", account_id: "acc-2", provider: "claude" },
            { agent_id: "b", account_id: "acc-2", provider: "claude" },
        ]);
        expect(await accountToReconnect("a", claude)).toBe("acc-2");
        expect(listAll).not.toHaveBeenCalled();
    });
});
