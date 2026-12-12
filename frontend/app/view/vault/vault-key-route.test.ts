// The DeepSeek key's route on a page with no host: what counts as answerable there, that the key reaches the person's own
// route and nowhere else, and that the pending request is read back so its card survives a reload (task #49948).

import { beforeEach, describe, expect, it, vi } from "vitest";

const { vaultKey } = vi.hoisted(() => ({ vaultKey: vi.fn(async (_args: Record<string, unknown>) => ({ id: "entry-1" }) as Record<string, unknown>) }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vaultKey } }) }));

import { deepSeekKeyRequestId, declineRequest, refreshVaultRequests, saveDeepSeekKey, vaultRequestAnswerable, vaultRequests } from "./vault-store";

beforeEach(() => {
    vaultKey.mockClear();
    vaultKey.mockImplementation(async () => ({ id: "entry-1" }));
});

describe("a page with no host", () => {
    it("answers an agent's request through the person's own route", async () => {
        expect(vaultRequestAnswerable()).toBe(true);
        await saveDeepSeekKey("sk-test-0123456789", "req-1");
        expect(vaultKey).toHaveBeenCalledWith({ op: "save", key: "sk-test-0123456789", request_id: "req-1" });
    });

    it("declines through it, and Not now takes it", async () => {
        await declineRequest("req-2");
        expect(vaultKey).toHaveBeenCalledWith({ op: "decline", request_id: "req-2" });
    });

    it("reads back the one request it may answer, so a reload still shows its card", async () => {
        const request = {
            id: "req-3",
            agent: "deephar",
            kind: "api-key",
            label: "DeepSeek API key",
            why: "it needs the key",
            requested_ms: 1,
            block_id: "block",
            pane: "pane",
            vault: "",
        };
        vaultKey.mockImplementation(async (args) => (args.op === "request" ? { request } : { id: "entry-1" }));
        await refreshVaultRequests();
        expect(vaultKey).toHaveBeenCalledWith({ op: "request" });
        expect(vaultRequests()?.map((r) => r.id)).toEqual(["req-3"]);
        expect(deepSeekKeyRequestId()).toBe("req-3");
    });
});
