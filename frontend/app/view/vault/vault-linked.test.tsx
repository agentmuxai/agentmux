// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A linked entry in the pane: its badges and what it says of its key, that it offers no value to show, what a check
 *  of its place found, the form's inputs for one, and the questions that make or change one. Every place named here
 *  is invented. */

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

let uses: UseRequest[] = [];
let entries: VaultEntryInfo[] = [];
const vault = vi.fn(async (op: string, _args?: Record<string, unknown>): Promise<unknown> => {
    if (op === "list") return { entries, problem: null, requests: [], uses, backend: "keychain" };
    if (op === "check_source") return { checked: { id: "api-key-invoice", label: "Invoice provider key", outcome: "present", source: "aws-secret:prod/invoice-sync#api.token", checked_at: 1 } };
    return {};
});
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vault } }) }));
const copied = vi.fn(async (_text: string) => {});
vi.mock("@/util/clipboard", () => ({ writeText: (text: string) => copied(text) }));

import { VaultEntries } from "./vault-entries";
import { VaultEntryForm } from "./vault-entry-form";
import { isBacked, isLinked, linkFields, uncheckedDays } from "./vault-linked";
import { sourceCheck } from "./vault-source";
import { resetPinnedCard } from "./vault-details-card";
import { refreshVault } from "./vault-store";

const PLACE = { source_kind: "aws-secret", source_location: "prod/invoice-sync", source_key: "api.token", source_region: "eu-west-1" };
const SAID = { readers: "invoice-sync (lambda): at run time\nrelease (workflow): on a tag", rotated: "2026-10-01", copies: "github-secret: example-org/example-app#EXAMPLE_TOKEN" };
const DAY = 24 * 60 * 60 * 1000;

const entry = (over: Partial<VaultEntryInfo> = {}): VaultEntryInfo => ({
    id: "api-key-invoice",
    kind: "api-key",
    section: "api-keys",
    label: "Invoice provider key",
    vault_id: "personal",
    fields: { link: "only", ...PLACE, ...SAID },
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

const calls = (op: string) => vault.mock.calls.filter((c) => c[0] === op).map((c) => c[1] ?? {});
const row = (id: string) => document.querySelector(`tr[data-entry="${id}"]`) as HTMLElement;
/** Opens an entry's details panel (it lives in document.body, outside the row) and returns it. */
const openPanel = (label: string): HTMLElement => {
    fireEvent.click(screen.getByRole("button", { name: `Details of ${label}` }));
    return document.querySelector<HTMLElement>(".vault-details")!;
};

beforeEach(() => {
    vault.mockClear();
    copied.mockClear();
    uses = [];
    entries = [];
});
afterEach(() => {
    resetPinnedCard();
    cleanup();
});

describe("a linked entry's fields and what a check of its place found", () => {
    it("is marked by link: only, and saves a date of last change for a link alone", () => {
        expect(isLinked({ link: "only" })).toBe(true);
        expect(isLinked({ source_kind: "aws-secret" })).toBe(false);
        expect(linkFields({ link: "only", readers: " a \n\n b ", rotated: " 2026-10-01 ", copies: "", service: "Example" })).toEqual({ link: "only", readers: "a\nb", rotated: "2026-10-01" });
        expect(linkFields({ readers: "a", rotated: "2026-10-01" })).toEqual({ readers: "a" });
    });

    it("keeps a backed entry backed when its fields are saved", () => {
        expect(isLinked({ link: "backed" })).toBe(true);
        expect(isBacked({ link: "backed" })).toBe(true);
        expect(isBacked({ link: "only" })).toBe(false);
        expect(linkFields({ link: "backed", readers: "a", rotated: "2026-10-01" })).toEqual({ link: "backed", readers: "a", rotated: "2026-10-01" });
    });

    it("says the place is there, changed or missing, and why", () => {
        const at = Date.now() - 60_000;
        expect(sourceCheck({ source_checked: { at, outcome: "present" } })).toMatchObject({ state: "present", text: expect.stringContaining("it is there, checked") });
        const changed = sourceCheck({ source_checked: { at, outcome: "changed since recorded: the place last changed on 2026-11-02, after the 2026-10-01 recorded" } });
        expect(changed?.state).toBe("changed");
        expect(changed?.text).toMatch(/^changed since recorded, checked .*: the place last changed on 2026-11-02, after the 2026-10-01 recorded$/);
        expect(sourceCheck({ source_checked: { at, outcome: "missing: AWS has no secret by that id, in that region" } })).toMatchObject({ state: "missing", text: expect.stringContaining(": AWS has no secret by that id") });
        expect(sourceCheck({ source_checked: { at, outcome: "could not read: AWS refused: this identity can't read that secret" } })?.state).toBe("unread");
    });

    it("counts a link as unchecked once its newest check is more than 30 days old", () => {
        const now = 100 * DAY;
        const linked = { link: "only", ...PLACE };
        expect(uncheckedDays({ fields: linked, source_checked: { at: now - 45 * DAY, outcome: "present" } }, now)).toBe(45);
        expect(uncheckedDays({ fields: linked, source_checked: { at: now - 30 * DAY, outcome: "present" } }, now)).toBeNull();
        expect(uncheckedDays({ fields: linked }, now)).toBeNull();
        expect(uncheckedDays({ fields: PLACE, source_checked: { at: now - 45 * DAY, outcome: "same" } }, now)).toBeNull();
    });
});

describe("a linked entry in the list", () => {
    it("has its badges, where the key is kept, who reads it, and no value to show", async () => {
        entries = [entry({ source_checked: { at: Date.now() - 45 * DAY, outcome: "present" } })];
        await refreshVault();
        render(() => <VaultEntries section="api-keys" />);
        const line = row("api-key-invoice");
        expect(line.textContent).toContain("Linked");
        expect(line.textContent).toContain("Readable outside the Vault");
        expect(line.querySelector(".vault-value")?.textContent).toBe("no value kept");
        expect(screen.queryByRole("button", { name: "Show or copy" })).toBeNull();

        fireEvent.click(screen.getByRole("button", { name: "Copy the place" }));
        await waitFor(() => expect(copied).toHaveBeenCalledWith("prod/invoice-sync"));

        // Where the key is kept, who reads it and what a check found are in the entry's panel, not on the row.
        const panel = openPanel("Invoice provider key");
        expect(line.textContent).not.toContain("Kept at:");
        expect(panel.textContent).toContain("Kept at: AWS secret prod/invoice-sync, key api.token");
        expect(panel.querySelector('[data-check="present"]')?.textContent).toContain("it is there, checked");
        expect(panel.querySelector("[data-unchecked]")?.textContent).toContain("unchecked for 45 days");
        expect(panel.querySelector('[data-said="readers"]')?.textContent).toBe("Read by: invoice-sync (lambda): at run time; release (workflow): on a tag");
        expect(panel.querySelector('[data-said="rotated"]')?.textContent).toBe("Last changed, as recorded: 2026-10-01");
        expect(panel.querySelector('[data-said="copies"]')?.textContent).toBe("Also kept at: github-secret: example-org/example-app#EXAMPLE_TOKEN");
        fireEvent.click(within(panel).getByRole("button", { name: "Check the place" }));
        await waitFor(() => expect(calls("check_source")).toEqual([{ id: "api-key-invoice" }]));
    });

    it("says a delete removes the record of where the key lives, and for an entry that holds a value, the value", async () => {
        entries = [entry(), entry({ id: "api-key-staging", label: "Staging database", fields: { ...PLACE }, parts_set: ["value"], tail: "k4vz" })];
        await refreshVault();
        render(() => <VaultEntries section="api-keys" />);
        fireEvent.click(within(openPanel("Invoice provider key")).getByRole("button", { name: "Delete" }));
        const asked = await screen.findByRole("dialog");
        expect(asked.textContent).toContain("Delete Invoice provider key?");
        expect(asked.textContent).toContain("This entry holds no value. Deleting it removes the record of where the key lives from this computer. The key itself is not touched.");
        expect(asked.textContent).not.toContain("Its value is deleted");
        fireEvent.click(within(asked).getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

        fireEvent.click(within(openPanel("Staging database")).getByRole("button", { name: "Delete" }));
        const other = await screen.findByRole("dialog");
        expect(other.textContent).toContain("Its value is deleted from this computer.");
        expect(other.textContent).not.toContain("holds no value");
    });

    it("says what the newest check found of each other place, or that it can't be checked from here", async () => {
        const [ci, replica, spare] = ["github-secret: example-org/example-app#EXAMPLE_TOKEN", "aws-secret: prod/invoice-sync-replica#api.token", "aws-secret: prod/invoice-sync-spare"];
        entries = [
            entry({
                fields: { link: "only", ...PLACE, copies: [ci, replica, spare].join("\n") },
                copies_checked: [
                    { place: ci, cannot: "this kind of place can't be described from here: only an AWS secret is, today" },
                    { place: replica, cannot: "", checked: { at: Date.now() - 2 * DAY, outcome: "changed since recorded: the place last changed on 2026-11-02, after the 2026-10-01 recorded" } },
                    { place: spare, cannot: "" },
                ],
            }),
        ];
        await refreshVault();
        render(() => <VaultEntries section="api-keys" />);
        const said = openPanel("Invoice provider key").querySelector('[data-said="copies"]')!;
        const note = (place: string) => said.querySelector(`[data-copy-check="${place}"]`)!;
        expect(note(ci).textContent?.trim()).toBe("· can't be checked from here");
        expect(note(replica).textContent).toContain("the place last changed on 2026-11-02, after the 2026-10-01 recorded");
        expect(note(spare).textContent?.trim()).toBe("· not checked yet");
        // Only the place found changed is marked.
        expect([ci, replica, spare].map((p) => note(p).classList.contains("vault-expiry-warn"))).toEqual([false, true, false]);
        // The places themselves read as before, each followed by its note.
        expect(said.textContent?.replace(/\s+/g, " ")).toContain(`Also kept at: ${ci} · can't be checked from here; ${replica} · `);
    });

    it("marks a backed entry as managed in AWS Secrets Manager, still readable outside the Vault, with no value kept", async () => {
        entries = [entry({ fields: { link: "backed", ...PLACE } })];
        await refreshVault();
        render(() => <VaultEntries section="api-keys" />);
        const line = row("api-key-invoice");
        expect(line.textContent).toContain("Managed in AWS Secrets Manager");
        expect(line.textContent).not.toContain("Linked");
        expect(line.textContent).toContain("Readable outside the Vault");
        expect(line.querySelector(".vault-value")?.textContent).toBe("read from AWS at each use");
        expect(screen.queryByRole("button", { name: "Show or copy" })).toBeNull();
        expect(screen.getByRole("button", { name: "Copy the place" })).toBeTruthy();
    });

    it("leaves an entry that holds its value as it was", async () => {
        entries = [entry({ id: "api-key-staging", label: "Staging database", fields: { ...PLACE }, parts_set: ["value"], tail: "k4vz" })];
        await refreshVault();
        render(() => <VaultEntries section="api-keys" />);
        const line = row("api-key-staging");
        expect(line.textContent).not.toContain("Linked");
        expect(line.textContent).toContain("•••• k4vz");
        expect(screen.getByRole("button", { name: "Show or copy" })).toBeTruthy();
        const panel = openPanel("Staging database");
        expect(panel.textContent).not.toContain("Linked");
        expect(panel.textContent).toContain("Machine copy: AWS secret prod/invoice-sync");
        expect(within(panel).getByRole("button", { name: "Check the machine copy" })).toBeTruthy();
    });
});

describe("a linked entry in the form", () => {
    it("has no value to type, and a save keeps the link and what it says", async () => {
        render(() => <VaultEntryForm target={{ mode: "edit", entry: entry() }} onClose={() => {}} />);
        expect(screen.getByText("This entry holds no value. It says where the key lives and who reads it.")).toBeTruthy();
        expect(screen.queryByLabelText("Key")).toBeNull();
        expect(screen.queryByLabelText("Link only")).toBeNull();
        expect((screen.getByLabelText("Who reads it") as HTMLTextAreaElement).value).toBe(SAID.readers);
        fireEvent.input(screen.getByLabelText("Last changed"), { target: { value: "2026-11-02" } });
        fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
        await waitFor(() => expect(calls("update")).toHaveLength(1));
        const sent = calls("update")[0];
        expect(sent.fields).toEqual({ link: "only", ...PLACE, ...SAID, rotated: "2026-11-02" });
        expect(sent.parts).toEqual({});
        expect(sent.clear).toEqual([]);
    });

    it("makes a new entry a link with a switch, which takes the value's input away", async () => {
        render(() => <VaultEntryForm target={{ mode: "new", section: "api-keys" }} onClose={() => {}} />);
        fireEvent.input(screen.getByLabelText("Label"), { target: { value: "Invoice provider key" } });
        fireEvent.input(screen.getByLabelText("Key"), { target: { value: "typed-before-the-switch" } });
        fireEvent.click(screen.getByLabelText("Link only"));
        expect(screen.queryByLabelText("Key")).toBeNull();
        fireEvent.input(screen.getByLabelText("Secret"), { target: { value: "prod/invoice-sync" } });
        fireEvent.input(screen.getByLabelText("Who reads it"), { target: { value: "invoice-sync (lambda): at run time" } });
        fireEvent.click(screen.getByRole("button", { name: "Save to Vault" }));
        await waitFor(() => expect(calls("create")).toHaveLength(1));
        const sent = calls("create")[0];
        expect(sent.fields).toEqual({ link: "only", source_kind: "aws-secret", source_location: "prod/invoice-sync", readers: "invoice-sync (lambda): at run time" });
        expect(sent.parts).toEqual({});
    });
});
