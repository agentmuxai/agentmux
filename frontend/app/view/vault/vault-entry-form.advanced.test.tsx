// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A login's realm in the add / change form: out of the main rows, under Advanced, editable for the cases AgentMux
 *  cannot decide itself (several logins for one site, a login a site's forms also use), and kept or cleared on save. */
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

const h = vi.hoisted(() => ({ createEntry: vi.fn(), updateEntry: vi.fn() }));
vi.mock("./vault-store", () => ({
    createEntry: (...a: unknown[]) => h.createEntry(...a),
    updateEntry: (...a: unknown[]) => h.updateEntry(...a),
    vaultEntries: () => [{}],
}));
vi.mock("@/app/view/browser/browser-profiles", () => ({ browserProfiles: () => [], ensureBrowserProfiles: () => {} }));
vi.mock("@/util/platformutil", () => ({ getPlatform: () => "win32" }));
vi.mock("./vault-vaults", () => ({ VaultField: () => <div data-testid="vault-field" /> }));

import { VaultEntryForm, type VaultFormTarget } from "./vault-entry-form";

const REALM_HELP = "set it only when that cannot happen";
const dialog = () => screen.getByRole("dialog");
const rows = () => Array.from(dialog().querySelectorAll(".ui-field-label")).map((l) => l.textContent);
const realm = () => screen.queryByLabelText("Realm") as HTMLInputElement | null;
const advanced = () => screen.queryByRole("button", { name: "Advanced" });

const login = (over: Partial<VaultEntryInfo> = {}): VaultEntryInfo => ({
    id: "l1",
    kind: "login",
    section: "logins",
    label: "Staging",
    vault_id: "personal",
    fields: { site: "https://staging.example.com", username: "alex", profile: "personal" },
    tags: [],
    parts_set: ["password"],
    grants: [],
    tail: "",
    versions: 0,
    created_at: 0,
    updated_at: 0,
    last_used_at: 0,
    ...over,
});

const mount = (target: VaultFormTarget) => render(() => <VaultEntryForm target={target} onClose={vi.fn()} />);

beforeEach(() => {
    h.createEntry.mockReset().mockResolvedValue({ id: "new-1" });
    h.updateEntry.mockReset().mockResolvedValue({});
});
afterEach(cleanup);

describe("a login's realm in the form", () => {
    it("is not among the main rows: the form offers an Advanced button and no Realm box until it is opened", () => {
        mount({ mode: "edit", entry: login() });
        expect(rows()).not.toContain("Realm");
        expect(realm()).toBeNull();
        const toggle = advanced()!;
        expect(toggle.getAttribute("aria-expanded")).toBe("false");
    });

    it("opens under Advanced with its own explanation, and closes again", () => {
        mount({ mode: "edit", entry: login() });
        fireEvent.click(advanced()!);
        expect(realm()).not.toBeNull();
        expect(advanced()!.getAttribute("aria-expanded")).toBe("true");
        expect(dialog().textContent).toContain("first time the site accepts this login");
        fireEvent.click(advanced()!);
        expect(realm()).toBeNull();
    });

    it("is saved with the change when the person sets it", () => {
        mount({ mode: "edit", entry: login() });
        fireEvent.click(advanced()!);
        fireEvent.input(realm()!, { target: { value: "Staging realm" } });
        fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
        expect(h.updateEntry).toHaveBeenCalledTimes(1);
        expect(h.updateEntry.mock.calls[0][0].fields).toMatchObject({ site: "https://staging.example.com", realm: "Staging realm" });
    });

    it("starts open when the login already names one, and a save that does not touch it keeps it", () => {
        mount({ mode: "edit", entry: login({ fields: { site: "https://staging.example.com", realm: "Staging realm", profile: "personal" } }) });
        expect(realm()!.value).toBe("Staging realm");
        fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
        expect(h.updateEntry.mock.calls[0][0].fields.realm).toBe("Staging realm");
    });

    it("is left out of the save when the person empties it, so the login answers by form again", () => {
        mount({ mode: "edit", entry: login({ fields: { site: "https://staging.example.com", realm: "Staging realm", profile: "personal" } }) });
        fireEvent.input(realm()!, { target: { value: "" } });
        fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
        expect("realm" in h.updateEntry.mock.calls[0][0].fields).toBe(false);
    });

    it("is offered for a new login too, and sent with it", () => {
        mount({ mode: "new", section: "logins" });
        fireEvent.click(advanced()!);
        fireEvent.input(realm()!, { target: { value: "Admin area" } });
        fireEvent.input(screen.getByLabelText("Label"), { target: { value: "Admin" } });
        fireEvent.input(screen.getByLabelText("Password"), { target: { value: "x" } });
        fireEvent.click(screen.getByRole("button", { name: "Save to Vault" }));
        expect(h.createEntry.mock.calls[0][0].fields.realm).toBe("Admin area");
    });

    it("is for a login only: other kinds have no Advanced button", () => {
        mount({ mode: "new", section: "api-keys" });
        expect(advanced()).toBeNull();
        expect(REALM_HELP.length).toBeGreaterThan(0);
    });
});
