// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    AccountKeyVerifyCommand: vi.fn(),
    LinkAgentIdentityCommand: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const accounts = vi.hoisted(() => ({ list: [] as unknown[] }));
vi.mock("@/app/view/identity/identity-model", () => ({
    refreshAccountCache: async () => accounts.list,
    keyName: (a: { name: string }) => a.name,
}));

import { saveKey, savedKeyFor, useSavedKey } from "./login-key";

const SECRET = "sk-test-0123456789";

beforeEach(() => {
    rpc.AccountKeyVerifyCommand.mockReset();
    rpc.LinkAgentIdentityCommand.mockReset();
    accounts.list = [];
});

describe("saveKey", () => {
    it("checks the key with the provider, then links the account to the agent", async () => {
        rpc.AccountKeyVerifyCommand.mockResolvedValue({ valid: true, accountId: "acc-1" });
        rpc.LinkAgentIdentityCommand.mockResolvedValue(undefined);
        expect(await saveKey("agent-1", "Pepz", "openai", ` ${SECRET} `)).toEqual({ error: null });
        expect(rpc.AccountKeyVerifyCommand).toHaveBeenCalledWith({}, { provider: "openai", name: "Pepz", kind: "api_key", apiKey: SECRET, validate: true });
        expect(rpc.LinkAgentIdentityCommand).toHaveBeenCalledWith({}, { agent_id: "agent-1", account_id: "acc-1", provider: "openai" });
    });

    it("links nothing when the provider refuses the key, and says so without the key", async () => {
        rpc.AccountKeyVerifyCommand.mockResolvedValue({ valid: false, error: "OpenAI rejected the key (401)" });
        const res = await saveKey("agent-1", "Pepz", "openai", SECRET);
        expect(res).toEqual({ error: "OpenAI rejected the key (401)" });
        expect(rpc.LinkAgentIdentityCommand).not.toHaveBeenCalled();
        expect(JSON.stringify(res)).not.toContain(SECRET);
    });

    it("asks for a name before anything is sent: no key is saved under a made-up one", async () => {
        expect(await saveKey("agent-1", "  ", "openai", SECRET)).toEqual({ error: "Give this key a name" });
        expect(rpc.AccountKeyVerifyCommand).not.toHaveBeenCalled();
    });

    it("asks nothing of the provider for an empty box", async () => {
        expect((await saveKey("agent-1", "Pepz", "openai", "  ")).error).toBe("Enter the key first.");
        expect(rpc.AccountKeyVerifyCommand).not.toHaveBeenCalled();
    });

    it("says in words that the provider refused a key it gave no reason for", async () => {
        rpc.AccountKeyVerifyCommand.mockResolvedValue({ valid: false });
        expect(await saveKey("agent-1", "Pepz", "openai", SECRET)).toEqual({ error: "OpenAI did not accept this key." });
    });

    it("reports a failed call as an error", async () => {
        rpc.AccountKeyVerifyCommand.mockRejectedValue(new Error("srv is not reachable"));
        expect(await saveKey("agent-1", "Pepz", "anthropic", SECRET)).toEqual({ error: "srv is not reachable" });
    });
});

describe("a key the Vault already holds", () => {
    it("is offered when an API key account for the service exists, and not for another service or a refused key", async () => {
        accounts.list = [
            { id: "a", name: "old", provider: "openai", kind: "api_key", status: "invalid", updated_at: "2026-12-01" },
            { id: "b", name: "work", provider: "openai", kind: "api_key", status: "valid", updated_at: "2026-12-10" },
            { id: "c", name: "other", provider: "anthropic", kind: "api_key", status: "valid", updated_at: "2026-12-12" },
            { id: "d", name: "oauth", provider: "openai", kind: "oauth", status: "valid", updated_at: "2026-12-13" },
        ];
        expect(await savedKeyFor("openai")).toEqual({ accountId: "b", name: "work" });
        expect(await savedKeyFor("google")).toBeNull();
    });

    it("is linked to the agent without asking for a key", async () => {
        rpc.LinkAgentIdentityCommand.mockResolvedValue(undefined);
        await useSavedKey("agent-1", "openai", "b");
        expect(rpc.LinkAgentIdentityCommand).toHaveBeenCalledWith({}, { agent_id: "agent-1", account_id: "b", provider: "openai" });
        expect(rpc.AccountKeyVerifyCommand).not.toHaveBeenCalled();
    });
});
