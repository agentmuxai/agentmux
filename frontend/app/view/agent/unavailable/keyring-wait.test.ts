// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A pane whose environment is sealed with a key in a locked keyring waits for the unlock, then starts. */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const loadVaultKeyring = vi.fn();
vi.mock("@/app/view/vault/vault-store", () => ({ loadVaultKeyring: () => loadVaultKeyring() }));

let meta: Record<string, unknown> = {};
const reloadMuxObject = vi.fn(async () => {});
vi.mock("@/app/store/global", () => ({ getBlockMetaKeyAtom: (_blockId: string, key: string) => () => meta[key] }));
vi.mock("@/app/store/mos", () => ({
    makeORef: (otype: string, oid: string) => `${otype}:${oid}`,
    reloadMuxObject: () => reloadMuxObject(),
}));

import { createKeyringGate, envIsSealed, paneLoad, waitsForKeyring } from "./keyring-wait";

const SEALED = "agentmux-sealed-block-env:1:00ff";
const sealedMeta = () => ({ "cmd:env": { AGENTMUX_AGENT_ID: SEALED, UNSET: "" } });
const plainMeta = () => ({ "cmd:env": { AGENTMUX_AGENT_ID: "oak" } });

beforeEach(() => {
    vi.useFakeTimers();
    meta = sealedMeta();
    loadVaultKeyring.mockReset().mockResolvedValue({ keyring_locked: true });
    reloadMuxObject.mockReset().mockImplementation(async () => {
        meta = plainMeta();
    });
});
afterEach(() => vi.useRealTimers());

describe("envIsSealed", () => {
    it("finds a sealed value in either shape of cmd:env, and nothing else", () => {
        expect(envIsSealed({ TOKEN: SEALED })).toBe(true);
        expect(envIsSealed(JSON.stringify({ TOKEN: SEALED }))).toBe(true);
        expect(envIsSealed({ TOKEN: "plain", N: 1 })).toBe(false);
        expect(envIsSealed("not json")).toBe(false);
        expect(envIsSealed(undefined)).toBe(false);
    });
});

describe("createKeyringGate", () => {
    it("starts a pane with nothing sealed at once, without asking about the keyring", async () => {
        meta = plainMeta();
        const start = vi.fn(async () => {});
        await createKeyringGate("plain").start(start);
        expect(start).toHaveBeenCalledOnce();
        expect(loadVaultKeyring).not.toHaveBeenCalled();
        expect(waitsForKeyring("plain")).toBe(false);
    });

    it("waits while the keyring is locked and, after the unlock, has the pane read again and loaded anew", async () => {
        const start = vi.fn(async () => {});
        const gate = createKeyringGate("locked");
        void gate.start(start);
        void gate.start(start);
        await vi.advanceTimersByTimeAsync(20_000);
        expect(start).not.toHaveBeenCalled();
        expect(waitsForKeyring("locked")).toBe(true);
        expect(reloadMuxObject).not.toHaveBeenCalled();

        expect(paneLoad("locked")).toBe(1);

        loadVaultKeyring.mockResolvedValue({ keyring_locked: false });
        await vi.advanceTimersByTimeAsync(10_000);
        // The history it showed was read without the key, so the view loads again and starts from there.
        expect(paneLoad("locked")).toBe(2);
        expect(start).not.toHaveBeenCalled();
        expect(waitsForKeyring("locked")).toBe(false);
        await createKeyringGate("locked").start(start);
        expect(start).toHaveBeenCalledOnce();
    });

    it("keeps waiting when a look at the keyring fails", async () => {
        const start = vi.fn(async () => {});
        void createKeyringGate("flaky").start(start);
        await vi.advanceTimersByTimeAsync(100);
        loadVaultKeyring.mockRejectedValue(new Error("no answer"));
        await vi.advanceTimersByTimeAsync(20_000);
        expect(start).not.toHaveBeenCalled();
        expect(waitsForKeyring("flaky")).toBe(true);
    });

    it("starts a pane that stays sealed with the keyring open, so that the start says why", async () => {
        loadVaultKeyring.mockResolvedValue({ keyring_locked: false });
        reloadMuxObject.mockImplementation(async () => {});
        const start = vi.fn(async () => {});
        void createKeyringGate("lost-key").start(start);
        await vi.advanceTimersByTimeAsync(30_000);
        expect(start).toHaveBeenCalledOnce();
        expect(paneLoad("lost-key")).toBe(1);
        expect(waitsForKeyring("lost-key")).toBe(false);
    });

    it("starts a sealed pane at once where the keyring can't lock", async () => {
        loadVaultKeyring.mockResolvedValue({ keyring_locked: false, can_lock: false });
        reloadMuxObject.mockImplementation(async () => {});
        const start = vi.fn(async () => {});
        void createKeyringGate("cant-lock").start(start);
        await vi.advanceTimersByTimeAsync(0);
        expect(start).toHaveBeenCalledOnce();
        expect(reloadMuxObject).toHaveBeenCalledTimes(1);
    });

    it("starts nothing once the pane is gone", async () => {
        const start = vi.fn(async () => {});
        const gate = createKeyringGate("closed");
        void gate.start(start);
        await vi.advanceTimersByTimeAsync(100);
        gate.dispose();
        loadVaultKeyring.mockResolvedValue({ keyring_locked: false });
        await vi.advanceTimersByTimeAsync(20_000);
        expect(start).not.toHaveBeenCalled();
        expect(waitsForKeyring("closed")).toBe(false);
    });
});
