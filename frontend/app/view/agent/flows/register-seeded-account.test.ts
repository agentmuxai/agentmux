// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";

const rpcMock = vi.hoisted(() => ({
    EnsureAccountDirCommand: vi.fn(),
    UpsertIdentityAccountCommand: vi.fn(),
    IdentityAccountSignedInCommand: vi.fn(),
}));

vi.mock("@/app/store/rpc-util", () => ({
    TabRpcClient: "mock-tab-client",
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        EnsureAccountDirCommand: (...args: unknown[]) => rpcMock.EnsureAccountDirCommand(...args),
        UpsertIdentityAccountCommand: (...args: unknown[]) => rpcMock.UpsertIdentityAccountCommand(...args),
        IdentityAccountSignedInCommand: (...args: unknown[]) => rpcMock.IdentityAccountSignedInCommand(...args),
    },
}));

import { ensureAccountDir, persistSeededAccount } from "./register-seeded-account";
import type { LogFn } from "../../../agent-model/types";

function makeLogger() {
    const logs: Array<{ channel: string; message: string; level?: string }> = [];
    const log: LogFn = vi.fn((channel: string, message: string, level?: string) => {
        logs.push({ channel, message, level });
    });
    return { log, logs };
}

describe("register-seeded-account", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    describe("ensureAccountDir", () => {
        it("returns accountId and dir on successful directory minting", async () => {
            const { log, logs } = makeLogger();
            rpcMock.EnsureAccountDirCommand.mockResolvedValueOnce({
                accountId: "acc-123",
                dir: "/home/user/.agentmux/accounts/claude/acc-123",
            });

            const res = await ensureAccountDir("claude", log);
            expect(res).toEqual({
                accountId: "acc-123",
                dir: "/home/user/.agentmux/accounts/claude/acc-123",
            });
            expect(rpcMock.EnsureAccountDirCommand).toHaveBeenCalledWith("mock-tab-client", {
                providerId: "claude",
                existingAccountId: undefined,
            });
            expect(logs).toEqual([]);
        });

        it("forwards existingAccountId when provided to resolve existing account dir", async () => {
            const { log, logs } = makeLogger();
            rpcMock.EnsureAccountDirCommand.mockResolvedValueOnce({
                accountId: "existing-acc-456",
                dir: "/home/user/.agentmux/accounts/gemini/existing-acc-456",
            });

            const res = await ensureAccountDir("gemini", log, "existing-acc-456");
            expect(res).toEqual({
                accountId: "existing-acc-456",
                dir: "/home/user/.agentmux/accounts/gemini/existing-acc-456",
            });
            expect(rpcMock.EnsureAccountDirCommand).toHaveBeenCalledWith("mock-tab-client", {
                providerId: "gemini",
                existingAccountId: "existing-acc-456",
            });
            expect(logs).toEqual([]);
        });

        it("returns server-minted accountId when server answers with different id than requested", async () => {
            const { log, logs } = makeLogger();
            rpcMock.EnsureAccountDirCommand.mockResolvedValueOnce({
                accountId: "server-minted-id",
                dir: "/home/user/.agentmux/accounts/claude/server-minted-id",
            });

            const res = await ensureAccountDir("claude", log, "requested-id");
            expect(res).toEqual({
                accountId: "server-minted-id",
                dir: "/home/user/.agentmux/accounts/claude/server-minted-id",
            });
            expect(res?.accountId).toBe("server-minted-id");
            expect(res?.accountId).not.toBe("requested-id");
            expect(logs).toEqual([]);
        });

        it("logs error and returns null when mint.dir is missing or empty", async () => {
            const { log, logs } = makeLogger();
            rpcMock.EnsureAccountDirCommand.mockResolvedValueOnce({
                accountId: "acc-123",
                dir: "",
            });

            const res = await ensureAccountDir("openai", log);
            expect(res).toBeNull();
            expect(logs).toEqual([
                {
                    channel: "auth",
                    message: "openai has no isolated config dir to seed into",
                    level: "error",
                },
            ]);
        });

        it("logs error and returns null when EnsureAccountDirCommand throws", async () => {
            const { log, logs } = makeLogger();
            rpcMock.EnsureAccountDirCommand.mockRejectedValueOnce(new Error("RPC timeout"));

            const res = await ensureAccountDir("claude", log);
            expect(res).toBeNull();
            expect(logs).toEqual([
                {
                    channel: "auth",
                    message: "couldn't allocate an account directory: RPC timeout",
                    level: "error",
                },
            ]);
        });

        it("logs plain string error without message property in catch", async () => {
            const { log, logs } = makeLogger();
            rpcMock.EnsureAccountDirCommand.mockRejectedValueOnce("raw string failure in ensureAccountDir");

            const res = await ensureAccountDir("claude", log);
            expect(res).toBeNull();
            expect(logs).toEqual([
                {
                    channel: "auth",
                    message: "couldn't allocate an account directory: raw string failure in ensureAccountDir",
                    level: "error",
                },
            ]);
            expect(logs[0].message).not.toContain("undefined");
        });
    });

    describe("persistSeededAccount", () => {
        it("persists exact account row and notifies signed in again on success", async () => {
            const { log, logs } = makeLogger();
            rpcMock.UpsertIdentityAccountCommand.mockResolvedValueOnce({});
            rpcMock.IdentityAccountSignedInCommand.mockResolvedValueOnce({});

            const res = await persistSeededAccount(
                "claude",
                "acc-789",
                "/home/user/.agentmux/accounts/claude/acc-789",
                log,
            );

            expect(res).toEqual({ accountId: "acc-789", dir: "/home/user/.agentmux/accounts/claude/acc-789" });
            expect(rpcMock.UpsertIdentityAccountCommand).toHaveBeenCalledWith("mock-tab-client", {
                id: "acc-789",
                name: "claude-oauth",
                provider: "claude",
                kind: "oauth",
                secret_ref: {
                    backend: "oauth_config_dir",
                    dir: "/home/user/.agentmux/accounts/claude/acc-789",
                },
                status: "valid",
            });
            expect(rpcMock.IdentityAccountSignedInCommand).toHaveBeenCalledWith("mock-tab-client", {
                account_id: "acc-789",
            });
            expect(logs).toEqual([
                {
                    channel: "auth",
                    message: "registered a real account (Connectors → Accounts) from your existing login",
                    level: undefined,
                },
            ]);
        });

        it("answers with the login already held, when the sign-in was for an account AgentMux has", async () => {
            const { log } = makeLogger();
            rpcMock.UpsertIdentityAccountCommand.mockResolvedValueOnce({});
            rpcMock.IdentityAccountSignedInCommand.mockResolvedValueOnce({ account_id: "held", config_dir: "/held-dir" });

            expect(await persistSeededAccount("claude", "new", "/new-dir", log)).toEqual({ accountId: "held", dir: "/held-dir" });
        });

        it("returns false, logs error, and does NOT call signedIn when UpsertIdentityAccountCommand fails", async () => {
            const { log, logs } = makeLogger();
            rpcMock.UpsertIdentityAccountCommand.mockRejectedValueOnce(new Error("database locked"));

            const res = await persistSeededAccount("claude", "acc-fail", "/path/to/dir", log);

            expect(res).toBeNull();
            expect(rpcMock.IdentityAccountSignedInCommand).not.toHaveBeenCalled();
            expect(logs).toEqual([
                {
                    channel: "auth",
                    message: "credential seeded but the account couldn't be registered in Connectors → Accounts: database locked",
                    level: "error",
                },
            ]);
        });

        it("logs plain string error without message property when upsert throws", async () => {
            const { log, logs } = makeLogger();
            rpcMock.UpsertIdentityAccountCommand.mockRejectedValueOnce("raw string upsert error");

            const res = await persistSeededAccount("claude", "acc-str", "/path/to/dir", log);
            expect(res).toBeNull();
            expect(logs).toEqual([
                {
                    channel: "auth",
                    message: "credential seeded but the account couldn't be registered in Connectors → Accounts: raw string upsert error",
                    level: "error",
                },
            ]);
            expect(logs[0].message).not.toContain("undefined");
        });

        it("returns true and logs warning when IdentityAccountSignedInCommand fails after successful upsert", async () => {
            const { log, logs } = makeLogger();
            rpcMock.UpsertIdentityAccountCommand.mockResolvedValueOnce({});
            rpcMock.IdentityAccountSignedInCommand.mockRejectedValueOnce(new Error("srv dropped notification"));

            const res = await persistSeededAccount("claude", "acc-warn", "/path/to/dir", log);

            expect(res).toEqual({ accountId: "acc-warn", dir: "/path/to/dir" });
            expect(rpcMock.UpsertIdentityAccountCommand).toHaveBeenCalledTimes(1);
            expect(rpcMock.IdentityAccountSignedInCommand).toHaveBeenCalledTimes(1);
            expect(logs).toEqual([
                {
                    channel: "auth",
                    message: "registered a real account (Connectors → Accounts) from your existing login",
                    level: undefined,
                },
                {
                    channel: "auth",
                    message: "couldn't tell AgentMux the account is signed in again: srv dropped notification",
                    level: "warn",
                },
            ]);
        });

        it("logs plain string error without message property when signedIn throws", async () => {
            const { log, logs } = makeLogger();
            rpcMock.UpsertIdentityAccountCommand.mockResolvedValueOnce({});
            rpcMock.IdentityAccountSignedInCommand.mockRejectedValueOnce("raw string signedIn warning");

            const res = await persistSeededAccount("claude", "acc-str", "/path/to/dir", log);
            expect(res).toEqual({ accountId: "acc-str", dir: "/path/to/dir" });
            expect(logs).toEqual([
                {
                    channel: "auth",
                    message: "registered a real account (Connectors → Accounts) from your existing login",
                    level: undefined,
                },
                {
                    channel: "auth",
                    message: "couldn't tell AgentMux the account is signed in again: raw string signedIn warning",
                    level: "warn",
                },
            ]);
            expect(logs[1].message).not.toContain("undefined");
        });
    });
});
