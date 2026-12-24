// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What srv said while the socket was down is lost, so the Vault is read again after a reconnect. And
 *  "Seen all" covers only the changes the person was shown. */

import { createRoot } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

const reconnect: Array<() => void> = [];
vi.mock("@/app/store/domain-store", () => ({
    onReconnectRefresh: (f: () => void) => {
        reconnect.push(f);
        return () => {};
    },
}));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

let changes: Array<{ seq: number; kind: string }> = [];
const vault = vi.fn(async (op: string, _args?: unknown): Promise<unknown> => {
    if (op === "list") return { entries: [], problem: null, requests: [], uses: [], backend: "keychain" };
    if (op === "requests") return { requests: [], uses: [] };
    if (op === "agent_changes") return { changes };
    return {};
});
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vault } }) }));

import { currentVaults, followVault, holdVaultShown, markAllChangesSeen, refreshChanges, vaultChangedMs } from "./vault-store";

const calls = (op: string) => vault.mock.calls.filter((c) => c[0] === op);
const settle = () => new Promise((r) => setTimeout(r, 10));
const reconnected = async () => {
    for (const f of reconnect) f();
    await settle();
};
const show = () =>
    createRoot((dispose) => {
        const release = holdVaultShown();
        return () => {
            release();
            dispose();
        };
    });

describe("the Vault after a reconnect", () => {
    beforeEach(() => vault.mockClear());

    it("reads the agents' requests again, and the list only for a view on screen", async () => {
        followVault();
        followVault();
        expect(reconnect).toHaveLength(1);

        await reconnected();
        expect(calls("requests")).toHaveLength(1);
        expect(calls("list")).toHaveLength(0);

        const release = show();
        await settle();
        vault.mockClear();
        await reconnected();
        expect(calls("requests")).toHaveLength(1);
        expect(calls("list")).toHaveLength(1);
        release();
    });

    it("takes what was read before it as stale, so a view that comes back reads again", async () => {
        followVault();
        show()();
        await settle();
        const before = vaultChangedMs();
        vault.mockClear();

        await reconnected();
        expect(vaultChangedMs()).toBeGreaterThan(before);
        expect(currentVaults()).toBeNull();

        const release = show();
        await settle();
        expect(calls("list")).toHaveLength(1);
        release();
    });
});

describe("Seen all", () => {
    beforeEach(() => vault.mockClear());

    it("covers up to the newest change shown, and no proposal", async () => {
        changes = [
            { seq: 9, kind: "proposal" },
            { seq: 3, kind: "added" },
            { seq: 5, kind: "new value" },
        ];
        await refreshChanges();
        await markAllChangesSeen();
        expect(calls("changes_seen_all")).toEqual([["changes_seen_all", { through: 5 }]]);
    });

    it("covers nothing when only proposals are shown", async () => {
        changes = [{ seq: 9, kind: "proposal" }];
        await refreshChanges();
        await markAllChangesSeen();
        expect(calls("changes_seen_all")).toEqual([["changes_seen_all", { through: 0 }]]);
    });
});
