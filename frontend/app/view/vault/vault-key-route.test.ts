// The DeepSeek key's route on a page with no host: what counts as answerable there, and that the key reaches the person's
// own route and nowhere else (task #49948).

import { beforeEach, describe, expect, it, vi } from "vitest";

const { vaultKey } = vi.hoisted(() => ({ vaultKey: vi.fn(async (_args: Record<string, unknown>) => ({ id: "entry-1" })) }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vaultKey } }) }));

import { declineRequest, saveDeepSeekKey, vaultRequestAnswerable } from "./vault-store";

beforeEach(() => vaultKey.mockClear());

describe("a page with no host", () => {
    it("answers an agent's request through the person's own route", async () => {
        expect(vaultRequestAnswerable()).toBe(true);
        await saveDeepSeekKey("sk-test-0123456789", "req-1");
        expect(vaultKey).toHaveBeenCalledWith({ key: "sk-test-0123456789", request_id: "req-1" });
    });

    it("declines through it, and Not now takes it", async () => {
        await declineRequest("req-2");
        expect(vaultKey).toHaveBeenCalledWith({ decline: true, request_id: "req-2" });
    });
});
