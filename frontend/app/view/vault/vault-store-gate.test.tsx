// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Vault's list opens the Vault key and decrypts every entry, which can make the OS ask for it, so
 *  it is read only while a Vault view is on screen (a hidden Warden section, a closed pane, never). */

import { createRoot } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

const handlers = new Map<string, (data: unknown) => void>();
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (event: string, f: (data: unknown) => void) => {
        handlers.set(event, f);
        return () => {};
    },
}));
const vault = vi.fn(async (op: string): Promise<unknown> => {
    if (op === "list") return { entries: [], problem: null, requests: [], uses: [], backend: "keychain" };
    return {};
});
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vault } }) }));

import { WpsEvent } from "@/app/store/mps-events";
import { dropVaultReads, followVault, forgetListRead, holdVaultShown } from "./vault-store";

const lists = () => vault.mock.calls.filter((c) => c[0] === "list").length;
const event = () => handlers.get(WpsEvent.Vault)?.({ requests: [], uses: [], changed_ms: Date.now() });
const settle = () => new Promise((r) => setTimeout(r, 10));

describe("when the Vault's list is read", () => {
    beforeEach(() => vault.mockClear());

    it("reads it only while a Vault view is on screen, and again when one next appears", async () => {
        followVault();
        // Never shown: an agent's request or use reads nothing, and decrypts nothing.
        event();
        await settle();
        expect(lists()).toBe(0);

        // Shown: read at once, then again on every change.
        const release = createRoot((dispose) => {
            const r = holdVaultShown();
            return () => {
                r();
                dispose();
            };
        });
        await settle();
        expect(lists()).toBe(1);
        event();
        await settle();
        expect(lists()).toBe(2);

        // Hidden (another Warden section, or closed): changes are not read.
        release();
        event();
        event();
        await settle();
        expect(lists()).toBe(2);

        // Shown again: read once, so it is current, then kept current.
        const again = holdVaultShown();
        await settle();
        expect(lists()).toBe(3);
        // A second view on screen at once doesn't read it again.
        const second = holdVaultShown();
        await settle();
        expect(lists()).toBe(3);
        second();
        again();
    });

    it("releases once however often it is called", async () => {
        const a = holdVaultShown();
        const b = holdVaultShown();
        a();
        a();
        event();
        await settle();
        const before = lists();
        event();
        await settle();
        expect(lists()).toBe(before + 1); // b still holds it
        b();
        event();
        await settle();
        expect(lists()).toBe(before + 1);
    });

    describe("a view that comes back a moment after it was hidden", () => {
        const comeBack = async () => {
            const release = holdVaultShown();
            await settle();
            release();
        };
        beforeEach(async () => {
            followVault();
            forgetListRead();
            await comeBack();
            vault.mockClear();
        });

        it("reads nothing when nothing changed", async () => {
            await comeBack();
            expect(lists()).toBe(0);
        });

        it("reads again after the Vault changed while it was hidden", async () => {
            event();
            await comeBack();
            expect(lists()).toBe(1);
        });

        it("reads again after every read was dropped (a lock or a sign-out), even within the time a read counts as current", async () => {
            dropVaultReads();
            await comeBack();
            expect(lists()).toBe(1);
        });

        it("reads again after an account signed in or out, which sends no Vault event", async () => {
            handlers.get(WpsEvent.IdentityAccountsChanged)?.(undefined);
            await comeBack();
            expect(lists()).toBe(1);
        });

        it("reads again after a read that failed, such as a locked keychain", async () => {
            // The failed read asks again at once on the next view, then the one after it is fresh.
            vault.mockImplementationOnce(async () => {
                throw new Error("keychain: locked");
            });
            forgetListRead();
            await comeBack();
            expect(lists()).toBe(1);
            await comeBack();
            expect(lists()).toBe(2);
            await comeBack();
            expect(lists()).toBe(2);
        });
    });
});
