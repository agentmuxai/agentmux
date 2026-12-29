// The DeepSeek key's route on a page with no host: what counts as answerable there, that the key reaches the person's own
// route and nowhere else, and that every waiting request is read back so each of their cards survives a reload
// (tasks #49948, #49949).

import { beforeEach, describe, expect, it, vi } from "vitest";

const { vaultKey } = vi.hoisted(() => ({ vaultKey: vi.fn(async (_args: Record<string, unknown>) => ({ id: "entry-1" }) as Record<string, unknown>) }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vaultKey } }) }));

import { notifications, setNotifications } from "@/app/store/flash-notifications";
import { deepSeekKeyRequestIds, declineRequest, KEY_CALL_WAIT_MS, refreshVaultRequests, saveDeepSeekKey, vaultRequestAnswerable, vaultRequests } from "./vault-store";

beforeEach(() => {
    setNotifications([]);
    vaultKey.mockClear();
    vaultKey.mockImplementation(async () => ({ id: "entry-1" }));
});

/** One agent's request for the DeepSeek key. */
function request(id: string, agent: string) {
    return {
        id,
        agent,
        kind: "api-key",
        label: "DeepSeek API key",
        why: "it needs the key",
        requested_ms: 1,
        block_id: "block",
        pane: "pane",
        vault: "",
    };
}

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

    it("reads back every waiting request, so a reload still shows each agent its card", async () => {
        vaultKey.mockImplementation(async (args) => (args.op === "request" ? { requests: [request("req-3", "one"), request("req-4", "two")] } : { id: "entry-1" }));
        await refreshVaultRequests();
        expect(vaultKey).toHaveBeenCalledWith({ op: "request" });
        expect(vaultRequests()?.map((r) => r.id)).toEqual(["req-3", "req-4"]);
        expect(deepSeekKeyRequestIds()).toEqual(["req-3", "req-4"]);
    });

    const unread = () => notifications().filter((n) => n.id === "vault-key-requests-unread");

    it("says a read failed instead of showing that nobody waits, and takes the notice back once one works", async () => {
        vaultKey.mockImplementation(async () => ({ requests: [request("req-5", "one")] }));
        await refreshVaultRequests();
        vaultKey.mockImplementation(async () => {
            throw new Error("FORBIDDEN: only the person");
        });
        await refreshVaultRequests();
        await refreshVaultRequests();
        expect(deepSeekKeyRequestIds()).toEqual(["req-5"]);
        expect(unread()).toHaveLength(1);
        expect(unread()[0].message).toContain("FORBIDDEN: only the person");

        vaultKey.mockImplementation(async () => ({ requests: [] }));
        await refreshVaultRequests();
        expect(unread()).toHaveLength(0);
        expect(deepSeekKeyRequestIds()).toEqual([]);
    });

    it("gives up on a call that gets no answer, so the form is not left busy, and lets it be tried again", async () => {
        vi.useFakeTimers();
        try {
            vaultKey.mockImplementation(() => new Promise<Record<string, unknown>>(() => {}));
            const lost = expect(saveDeepSeekKey("sk-test-0123456789", "req-6")).rejects.toThrow("press Save again");
            await vi.advanceTimersByTimeAsync(KEY_CALL_WAIT_MS);
            await lost;
            const declined = expect(declineRequest("req-6")).rejects.toThrow("didn't answer");
            await vi.advanceTimersByTimeAsync(KEY_CALL_WAIT_MS);
            await declined;

            vaultKey.mockImplementation(async () => ({ id: "entry-1" }));
            await saveDeepSeekKey("sk-test-0123456789", "req-6");
            expect(vi.getTimerCount()).toBe(0);
        } finally {
            vi.useRealTimers();
        }
    });

    it("stays quiet on a server from before the command", async () => {
        vaultKey.mockImplementation(async () => {
            throw new Error("unknown command: vault.deepseek_key");
        });
        await refreshVaultRequests();
        expect(unread()).toHaveLength(0);
    });
});
