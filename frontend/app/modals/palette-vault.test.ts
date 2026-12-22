// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The palette's Vault entries (palette-vault.ts), built from a fixture list. The store's own
// loading (read only while a Vault view is on screen) is its tests' subject; here the palette's
// reading of a loaded list is — logins, API keys and notes by label, sensitive kinds and
// held-back entries skipped, nothing of an entry's fields indexed, and opening through the
// executor with a refusal that never names the entry. Every label here is invented.

import { beforeEach, describe, expect, it, vi } from "vitest";
import { vaultLabelEntries } from "./palette-vault";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import type { VaultSection } from "@/types/rpc/VaultSection";

const h = vi.hoisted(() => ({
    openDestination: vi.fn(async (..._args: unknown[]): Promise<unknown> => ({ outcome: "opened", label: "", blockId: "b1" })),
    showRefusal: vi.fn(),
}));

vi.mock("@/app/deeplinks/open", () => ({ openDestination: h.openDestination }));
vi.mock("@/app/deeplinks/refusal-notice", () => ({ showRefusal: h.showRefusal }));

beforeEach(() => {
    h.openDestination.mockClear();
    h.openDestination.mockResolvedValue({ outcome: "opened", label: "", blockId: "b1" });
    h.showRefusal.mockClear();
});

function entry(over: Partial<VaultEntryInfo> = {}): VaultEntryInfo {
    const base: VaultEntryInfo = {
        id: "entry-1",
        link_id: "opaque-1",
        kind: "login",
        section: "logins",
        label: "Example login",
        vault_id: "personal",
        fields: {},
        tags: [],
        parts_set: [],
        grants: [],
        tail: "",
        versions: 0,
        created_at: 0,
        updated_at: 0,
        last_used_at: 0,
    };
    return Object.assign(base, over);
}

const sectionKinds: [VaultSection, string][] = [
    ["logins", "login"],
    ["api-keys", "api-key"],
    ["notes", "note"],
];

describe("vault label entries", () => {
    it("lists logins, API keys and notes by label, with their section as the detail", () => {
        const entries = vaultLabelEntries(
            sectionKinds.map(([section, kind], i) => entry({ id: `e${i}`, kind, section, label: `Example ${i}` })),
            null,
            true,
        );
        expect(entries.map((e) => e.label)).toEqual(["Example 0", "Example 1", "Example 2"]);
        expect(entries.every((e) => e.category === "Vault" && e.detail)).toBe(true);
        expect(entries[1].keywords).toContain("api-key");
    });

    it("skips cards, bank accounts, ID kinds and every other kind entirely", () => {
        const skipped = ["card", "bank-account", "ssn", "passport", "drivers-licence", "passkey", "mystery"].map((kind, i) =>
            entry({ id: `s${i}`, kind, section: "cards", label: `Skipped ${i}` }),
        );
        expect(vaultLabelEntries(skipped, null, true)).toEqual([]);
    });

    it("skips an entry tagged master or person-only, however the tag is written", () => {
        const entries = vaultLabelEntries(
            [
                entry({ id: "a", label: "Kept login" }),
                entry({ id: "b", label: "Master login", tags: ["master"] }),
                entry({ id: "c", label: "Held login", tags: [" Person-Only "] }),
                entry({ id: "d", kind: "api-key", section: "api-keys", label: "Held key", tags: ["work", "MASTER"] }),
            ],
            null,
            true,
        );
        expect(entries.map((e) => e.label)).toEqual(["Kept login"]);
    });

    it("indexes no field, part, grant or tail of an entry — the label, section and kind only", () => {
        const [listed] = vaultLabelEntries(
            [
                entry({
                    label: "Example login",
                    fields: { site: "https://example.invalid", username: "someone-else-entirely" },
                    parts_set: ["password"],
                    grants: ["https://grant-only.invalid"],
                    tail: "tail-only-marker",
                }),
            ],
            null,
            true,
        );
        const carried = `${listed.label} ${listed.detail} ${listed.keywords} ${listed.id}`;
        expect(carried).not.toContain("someone-else-entirely");
        expect(carried).not.toContain("grant-only.invalid");
        expect(carried).not.toContain("tail-only-marker");
        expect(carried).not.toContain("example.invalid");
    });

    it("choosing an entry opens the Vault at it, by its opaque link id", async () => {
        const [listed] = vaultLabelEntries([entry({ link_id: "opaque-1" })], null, true);
        await listed.execute({ forceNew: false });
        expect(h.openDestination).toHaveBeenCalledWith(
            { view: "vault", place: "entry", values: { entry: "opaque-1" } },
            { source: { kind: "person", via: "palette" } },
        );
    });

    it("an entry with no link id gives no row: its own id is a slug of its label, and palette recents keep command ids in settings", () => {
        expect(vaultLabelEntries([entry({ link_id: undefined })], null, true)).toEqual([]);
        expect(vaultLabelEntries([entry({ link_id: "" })], null, true)).toEqual([]);
        expect(vaultLabelEntries([entry({ link_id: undefined, label: "Example login" })], null, true)[0]).toBeUndefined();
    });

    it("a refused open names no entry: the label never reaches the refusal", async () => {
        const refused = { outcome: "refused", label: "", reason: { code: "not_allowed", text: "No." } };
        h.openDestination.mockResolvedValueOnce(refused);
        await vaultLabelEntries([entry({ label: "Example login" })], null, true)[0].execute({ forceNew: false });
        expect(h.showRefusal).toHaveBeenCalledTimes(1);
        expect(h.showRefusal.mock.calls[0][0]).toBe(refused);
        expect(h.showRefusal.mock.calls[0][1]).not.toContain("Example login");
    });

    it("a Vault that has not loaded, or could not be opened, shows no rows", () => {
        expect(vaultLabelEntries(null, null, true)).toEqual([]);
        expect(vaultLabelEntries([entry()], "the values could not be opened", true)).toEqual([]);
        // A list read before the Vault last changed is stale (an entry may since have been
        // deleted, archived or tagged held-back): no rows until a Vault view reads it again.
        expect(vaultLabelEntries([entry()], null, false)).toEqual([]);
        expect(vaultLabelEntries([], null, true)).toEqual([]);
    });

    it("an entry with no label is not listed", () => {
        expect(vaultLabelEntries([entry({ label: "" }), entry({ id: "e2", label: "  " })], null, true)).toEqual([]);
    });
});
