// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A login and its passkeys in the list: each passkey follows the login of its account and is marked as under it, one that has no login
 *  there keeps its place, and no passkey offers its key to be shown. Every name and site here is invented. */
import { cleanup, render, screen, within } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

let entries: VaultEntryInfo[] = [];
const vault = vi.fn(async (op: string): Promise<unknown> => (op === "list" ? { entries, problem: null, requests: [], uses: [], backend: "keychain" } : {}));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vault } }) }));

import { VaultEntries } from "./vault-entries";
import { groupPasskeys } from "./vault-passkey-groups";
import { resetPinnedCard } from "./vault-details-card";
import { refreshVault } from "./vault-store";

const SITE = "https://accounts.example.test";
const entry = (id: string, kind: "login" | "passkey" | "note", label: string, fields: Record<string, string> = {}, over: Partial<VaultEntryInfo> = {}): VaultEntryInfo => ({
    id,
    kind,
    section: kind === "note" ? "notes" : "logins",
    label,
    vault_id: "personal",
    fields: kind === "note" ? fields : { site: SITE, username: "pat@example.test", ...fields },
    tags: [],
    parts_set: [],
    grants: [],
    tail: "",
    versions: 0,
    created_at: 1,
    updated_at: 1,
    last_used_at: 0,
    ...over,
});

const ids = (rows: VaultEntryInfo[]) => rows.map((e) => e.id);

beforeEach(() => {
    entries = [];
});
afterEach(() => {
    resetPinnedCard();
    cleanup();
});

describe("groupPasskeys", () => {
    it("puts each passkey right after the login of its site and user name, whatever the case", () => {
        const rows = [
            entry("p1", "passkey", "Example passkey", { site: "https://Accounts.Example.test", username: "PAT@example.test" }),
            entry("l1", "login", "Example"),
            entry("l2", "login", "Other", { site: "https://other.example.test" }),
            entry("p2", "passkey", "Example passkey 2"),
        ];
        const g = groupPasskeys(rows);
        expect(ids(g.rows)).toEqual(["l1", "p1", "p2", "l2"]);
        expect(g.under).toEqual({ p1: "Example", p2: "Example" });
    });

    it("leaves a passkey where it is when its login is not there, or names no user, or is in another Vault", () => {
        const rows = [
            entry("p1", "passkey", "Lonely", { site: "https://none.example.test" }),
            entry("l1", "login", "Example", {}, { vault_id: "work" }),
            entry("p2", "passkey", "Other Vault"),
            entry("p3", "passkey", "No name", { username: "" }),
            entry("l3", "login", "No name login", { username: "" }),
        ];
        const g = groupPasskeys(rows);
        expect(ids(g.rows)).toEqual(ids(rows));
        expect(g.under).toEqual({});
    });

    it("gives two logins of one account's passkeys to the first, and moves nothing else", () => {
        const rows = [entry("n1", "note", "A note"), entry("l1", "login", "First"), entry("l2", "login", "Second"), entry("p1", "passkey", "Key")];
        const g = groupPasskeys(rows);
        expect(ids(g.rows)).toEqual(["n1", "l1", "p1", "l2"]);
        expect(g.under).toEqual({ p1: "First" });
    });
});

describe("the list's rows", () => {
    it("shows a passkey under its login, marked, and offers no way to show its key", async () => {
        entries = [entry("p1", "passkey", "Example passkey"), entry("l1", "login", "Example"), entry("l2", "login", "Other", { site: "https://other.example.test" })];
        await refreshVault();
        render(() => <VaultEntries section="logins" />);
        const rows = [...document.querySelectorAll<HTMLElement>("tr[data-entry]")];
        expect(rows.map((r) => r.dataset.entry)).toEqual(["l1", "p1", "l2"]);
        expect(rows.map((r) => r.classList.contains("vault-entry-under"))).toEqual([false, true, false]);
        expect(rows[1].textContent).toContain("Passkey for the login Example");
        // The login and the other login can be shown or copied; the passkey cannot.
        expect(within(rows[0]).queryByRole("button", { name: "Show or copy" })).toBeTruthy();
        expect(within(rows[1]).queryByRole("button", { name: "Show or copy" })).toBeNull();
        expect(screen.getAllByRole("button", { name: "Show or copy" })).toHaveLength(2);
    });
});
