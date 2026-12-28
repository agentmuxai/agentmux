// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The wait for the keyring against the real object cache. Opening a sealed value changes nothing stored, so the block
 * srv gives after an unlock has the version the window already caches; only the transport is stood in for here.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ fetch: vi.fn(), keyring: vi.fn() }));

vi.mock("@/app/store/mps", () => ({ muxEventSubscribe: () => () => {} }));
vi.mock("@/app/store/mps-events", () => ({ WpsEvent: { MuxObjUpdate: "waveobj:update" } }));
vi.mock("@/util/endpoints", () => ({
    getWebServerEndpoint: () => "http://127.0.0.1:1",
    isWebServerEndpointSet: () => true,
}));
vi.mock("@/util/fetchutil", () => ({ fetch: (...a: any[]) => h.fetch(...a) }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ getAuthKey: () => "k" }) }));
vi.mock("@/app/view/vault/vault-store", () => ({ loadVaultKeyring: () => h.keyring() }));
vi.mock("@/app/store/global", async () => ({
    getBlockMetaKeyAtom: (await import("@/app/store/block-atom-cache")).getBlockMetaKeyAtom,
}));

import * as MOS from "@/app/store/mos";

import { createKeyringGate, paneLoad, waitsForKeyring } from "./keyring-wait";

const SEALED = "agentmux-sealed-block-env:1:00ff";

const block = (oid: string, version: number, value: string) =>
    ({ otype: "block", oid, version, meta: { "cmd:env": { TOKEN: value } } }) as any;
const push = (obj: any, updatetype = "update") =>
    MOS.updateMuxObject({ updatetype, otype: obj.otype, oid: obj.oid, obj } as any);
const answer = (data: unknown) => ({ ok: true, json: () => Promise.resolve({ data }) });
/** What srv gives for the block, from now on. */
const served = (data: () => unknown) => h.fetch.mockImplementation(async () => answer(data()));
const cached = (oid: string) => (MOS.getObjectValue(`block:${oid}`) as any)?.meta["cmd:env"].TOKEN;

const locked = () => h.keyring.mockResolvedValue({ keyring_locked: true });
const unlocked = () => h.keyring.mockResolvedValue({ keyring_locked: false });

/** A start that notes what the pane's environment held when it ran. */
const starting = (oid: string) => {
    const saw: unknown[] = [];
    return { saw, start: async () => void saw.push(cached(oid)) };
};

beforeEach(() => {
    vi.useFakeTimers();
    h.fetch.mockReset();
    h.keyring.mockReset();
});
afterEach(() => vi.useRealTimers());

describe("the wait for the keyring, with the real cache", () => {
    it("takes the opened values at the cached version, and starts once with them", async () => {
        push(block("same", 3, SEALED));
        served(() => block("same", 3, "open"));
        locked();
        const { saw, start } = starting("same");
        void createKeyringGate("same").start(start);
        await vi.advanceTimersByTimeAsync(5_000);
        expect(cached("same")).toBe(SEALED);

        unlocked();
        await vi.advanceTimersByTimeAsync(5_000);
        expect(cached("same")).toBe("open");
        expect(paneLoad("same")).toBe(2);
        // The view that loads anew starts it.
        await createKeyringGate("same").start(start);
        expect(saw).toEqual(["open"]);
    });

    it("keeps a newer cached version over what it reads", async () => {
        push(block("newer", 3, SEALED));
        served(() => block("newer", 3, "older"));
        locked();
        void createKeyringGate("newer").start(async () => {});
        await vi.advanceTimersByTimeAsync(100);
        push(block("newer", 4, "newer"));

        unlocked();
        await vi.advanceTimersByTimeAsync(5_000);
        expect(cached("newer")).toBe("newer");
    });

    it("waits with the panel up for a key srv takes up late, then starts with the values", async () => {
        push(block("late", 1, SEALED));
        let opens = false;
        served(() => block("late", 1, opens ? "open" : SEALED));
        locked();
        const { saw, start } = starting("late");
        void createKeyringGate("late").start(start);
        await vi.advanceTimersByTimeAsync(100);

        unlocked();
        await vi.advanceTimersByTimeAsync(12_000);
        expect(waitsForKeyring("late")).toBe(true);
        expect(paneLoad("late")).toBe(1);
        expect(saw).toEqual([]);

        opens = true;
        await vi.advanceTimersByTimeAsync(2_000);
        expect(waitsForKeyring("late")).toBe(false);
        expect(paneLoad("late")).toBe(2);
        await createKeyringGate("late").start(start);
        expect(saw).toEqual(["open"]);
    });

    it("does the same for a pane opened with the keyring already open, before srv has its key", async () => {
        push(block("early", 1, SEALED));
        let opens = false;
        served(() => block("early", 1, opens ? "open" : SEALED));
        unlocked();
        const { saw, start } = starting("early");
        void createKeyringGate("early").start(start);
        await vi.advanceTimersByTimeAsync(12_000);
        expect(saw).toEqual([]);

        opens = true;
        await vi.advanceTimersByTimeAsync(2_000);
        expect(saw).toEqual(["open"]);
    });

    it("starts after about 20 s with the keyring open and the values still sealed, without loading anew", async () => {
        push(block("lost", 1, SEALED));
        served(() => block("lost", 1, SEALED));
        locked();
        const { saw, start } = starting("lost");
        void createKeyringGate("lost").start(start);
        await vi.advanceTimersByTimeAsync(100);

        unlocked();
        await vi.advanceTimersByTimeAsync(19_000);
        expect(saw).toEqual([]);
        await vi.advanceTimersByTimeAsync(6_000);
        expect(saw).toEqual([SEALED]);
        expect(paneLoad("lost")).toBe(1);
        expect(waitsForKeyring("lost")).toBe(false);
    });
});

describe("reloadMuxObject with sameVersion", () => {
    it("is what takes the cached version: without it the cache stays", async () => {
        push(block("plain", 2, SEALED));
        served(() => block("plain", 2, "open"));
        await MOS.reloadMuxObject("block:plain");
        expect(cached("plain")).toBe(SEALED);
        await MOS.reloadMuxObject("block:plain", { sameVersion: true });
        expect(cached("plain")).toBe("open");
    });

    it("does not bring back a block deleted while it was read", async () => {
        push(block("gone", 2, SEALED));
        let land!: () => void;
        h.fetch.mockImplementationOnce(
            () => new Promise((resolve) => (land = () => resolve(answer(block("gone", 2, "open")))))
        );
        const read = MOS.reloadMuxObject("block:gone", { sameVersion: true });
        push(block("gone", 3, "x"), "delete");
        land();
        await read;
        expect(MOS.getObjectValue("block:gone")).toBeNull();
    });
});
