// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Vault pane: lists entries without values, saves and changes them
 *  through the host, fills an agent's request, and marks itself hidden from
 *  agents' captures (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5). */

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import type { AgentChange } from "@/types/rpc/AgentChange";
import type { VaultRequest } from "@/types/rpc/VaultRequest";

vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

let entries: VaultEntryInfo[] = [];
let requests: VaultRequest[] = [];
let pendingChanges: AgentChange[] = [];
let vaultInfos: unknown[] = [];
let keptRows: Array<{ label: string; what: string; managed_in: string }> = [];
const vault = vi.fn(async (op: string, _args?: Record<string, unknown>): Promise<unknown> => {
    if (op === "list") return { entries, problem: null, requests, backend: "keychain", vaults: vaultInfos };
    if (op === "create") return { id: "new-id" };
    if (op === "activity") return { activity: [] };
    if (op === "kept") return { kept: keptRows };
    if (op === "agent_changes") return { changes: pendingChanges };
    return {};
});
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vault } }) }));

import { setPlatform } from "@/util/platformutil";
import { focusHeldPlace } from "@/util/link-focus";
import { VaultViewModel } from "./vault-model";
import { focusedRequest, VaultView } from "./vault-view";
import { resetPinnedCard } from "./vault-details-card";
import { forgetListRead, refreshVault, VAULT_FRESH_MS } from "./vault-store";

const [blockMeta, setBlockMeta] = createSignal<Record<string, unknown>>({});
const [visibility, setVisibility] = createSignal<"active" | "dormant">("active");
const setMeta = vi.fn((patch: Record<string, unknown>) => {
    setBlockMeta((prev) => ({ ...prev, ...patch }));
    return Promise.resolve();
});

function ssn(over: Partial<VaultEntryInfo> = {}): VaultEntryInfo {
    return {
        id: "ssn-alex",
        kind: "ssn",
        section: "personal",
        label: "Alex",
        vault_id: "personal",
        fields: { owner: "Alex Doe" },
        tags: [],
        parts_set: ["value"],
        grants: [],
        tail: "6789",
        versions: 0,
        created_at: Date.now(),
        updated_at: Date.now(),
        last_used_at: 0,
        ...over,
    };
}

function apiKey(over: Partial<VaultEntryInfo> = {}): VaultEntryInfo {
    return ssn({ id: "api-key-payments", kind: "api-key", section: "api-keys", label: "Payments test key", fields: { service: "Payments" }, tail: "9f3a", ...over });
}

function login(over: Partial<VaultEntryInfo> = {}): VaultEntryInfo {
    return ssn({ id: "login-shop", kind: "login", section: "logins", label: "Shop", fields: { site: "https://shop.example.com", username: "sam" }, tail: "", ...over });
}

const ALL_SECTIONS = ["Personal data", "Cards and banks", "API keys", "Logins", "Notes", "Kept by AgentMux", "Activity"];
/** The list's sections, by name, in the order shown. */
const sectionNames = (container: HTMLElement) => Array.from(container.querySelectorAll(".vault-section")).map((s) => s.getAttribute("aria-label"));
const sectionOf = (container: HTMLElement, id: string) => container.querySelector(`.vault-section[data-section="${id}"]`) as HTMLElement;
/** The button in a section's head that folds and unfolds it. */
const toggleOf = (name: string) => within(screen.getByRole("region", { name })).getAllByRole("button")[0];

// jsdom has no layout: the view's width observer is a stand-in a test fires with the pane's width.
const sizeCallbacks: Array<(entries: unknown[]) => void> = [];
class FakeResizeObserver {
    constructor(cb: (entries: unknown[]) => void) {
        sizeCallbacks.push(cb);
    }
    observe() {}
    unobserve() {}
    disconnect() {}
}
const paneIsWide = (px: number) => sizeCallbacks.forEach((cb) => cb([{ contentRect: { width: px } }]));

let model: VaultViewModel;
function renderVault() {
    return render(() => {
        model = new VaultViewModel({ blockId: "vault-block", meta: blockMeta as any, setMeta, isFocused: () => false, visibility } as any);
        return <VaultView model={model} />;
    });
}

const calls = (op: string) => vault.mock.calls.filter((c) => c[0] === op).map((c) => c[1] ?? {});

describe("the Vault pane", () => {
    beforeEach(() => {
        entries = [ssn()];
        requests = [];
        pendingChanges = [];
        vaultInfos = [];
        vault.mockClear();
        forgetListRead();
        sizeCallbacks.length = 0;
        vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    });
    afterEach(() => {
        resetPinnedCard();
        cleanup();
        setBlockMeta({});
        setVisibility("active");
        setPlatform("win32");
        vi.unstubAllGlobals();
    });

    it("opens an entry's details in the pane they are asked in, with a second pane listing the same entry", async () => {
        renderVault();
        renderVault();
        await waitFor(() => expect(screen.getAllByRole("button", { name: "Details of Alex" })).toHaveLength(2));
        const [first, second] = screen.getAllByRole("button", { name: "Details of Alex" });
        const open = () => [first, second].map((b) => b.getAttribute("aria-expanded"));

        fireEvent.click(first);
        expect(open()).toEqual(["true", "false"]);
        expect(document.querySelectorAll(".vault-details")).toHaveLength(1);

        fireEvent.click(second);
        expect(open()).toEqual(["false", "true"]);
        expect(document.querySelectorAll(".vault-details")).toHaveLength(1);
    });

    it("lists an entry by label and last characters, and marks itself hidden from agents", async () => {
        const { container } = renderVault();
        await screen.findByText("Alex");
        expect(screen.getByText("•••• 6789")).toBeInTheDocument();
        // The row says who it is for under the label; the rest of its details are in the entry's panel.
        expect(document.querySelector('tr[data-entry="ssn-alex"] .vault-entry-subtitle')?.textContent).toContain("Alex Doe");
        expect(document.querySelector(".vault-details")).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Details of Alex" }));
        const panel = document.querySelector<HTMLElement>(".vault-details")!;
        expect(panel.querySelector(".vault-id")?.textContent).toBe("ssn-alex");
        expect(panel.textContent).toContain("Alex Doe");
        expect(screen.getByRole("dialog", { name: /Alex/ })).toContainElement(panel);
        expect(container.querySelector('[data-agent-hidden="vault"]')).not.toBeNull();
        // Shown: srv is told, so agents' whole-window captures of AgentMux are refused.
        await waitFor(() => expect(calls("on_screen")[0]).toEqual({ pane: "vault-block", on: true }));
        // One list of sections, a type each, then what AgentMux keeps and the Activity log, folded.
        expect(screen.queryByRole("tablist")).toBeNull();
        expect(sectionNames(container)).toEqual(ALL_SECTIONS);
        expect(sectionOf(container, "personal").querySelector(".vault-section__count")?.textContent).toBe("1");
        expect(sectionOf(container, "logins").querySelector(".vault-section__count")?.textContent).toBe("0");
        expect(toggleOf("Personal data").getAttribute("aria-expanded")).toBe("true");
        expect(toggleOf("Kept by AgentMux").getAttribute("aria-expanded")).toBe("false");
        expect(toggleOf("Activity").getAttribute("aria-expanded")).toBe("false");
        // Nothing of a folded section is read until it is opened.
        expect(calls("kept")).toEqual([]);
        expect(calls("activity")).toEqual([]);
    });

    it("narrows every section with one filter: a section with no match is left out, and clearing brings all back", async () => {
        entries = [ssn(), apiKey(), login()];
        const { container } = renderVault();
        await screen.findByText("Shop");
        const filter = screen.getByPlaceholderText("Filter the Vault");

        fireEvent.input(filter, { target: { value: "payments" } });
        expect(sectionNames(container)).toEqual(["API keys"]);
        expect(sectionOf(container, "api-keys").querySelector(".vault-section__count")?.textContent).toBe("1 of 1");
        expect(screen.queryByText("Alex")).toBeNull();

        // By its type's name as well as its own.
        fireEvent.input(filter, { target: { value: "login" } });
        expect(sectionNames(container)).toEqual(["Logins"]);

        fireEvent.input(filter, { target: { value: "no such entry" } });
        expect(sectionNames(container)).toEqual([]);
        expect(screen.getByText("No entry matches.")).toBeInTheDocument();

        fireEvent.input(filter, { target: { value: "" } });
        expect(sectionNames(container)).toEqual(ALL_SECTIONS);
        expect(screen.queryByText("No entry matches.")).toBeNull();
    });

    it("shows what a filter finds in a folded section, and folds it again when the filter is cleared", async () => {
        const { container } = renderVault();
        await screen.findByText("Alex");
        fireEvent.click(toggleOf("Personal data"));
        expect(toggleOf("Personal data").getAttribute("aria-expanded")).toBe("false");
        expect((sectionOf(container, "personal").querySelector(".vault-section__body") as HTMLElement).hidden).toBe(true);

        fireEvent.input(screen.getByPlaceholderText("Filter the Vault"), { target: { value: "alex" } });
        expect((sectionOf(container, "personal").querySelector(".vault-section__body") as HTMLElement).hidden).toBe(false);

        fireEvent.input(screen.getByPlaceholderText("Filter the Vault"), { target: { value: "" } });
        expect((sectionOf(container, "personal").querySelector(".vault-section__body") as HTMLElement).hidden).toBe(true);
    });

    it("offers Expiring soon while an entry has a date, across every type", async () => {
        const soon = new Date(Date.now() + 5 * 86_400_000).toISOString().slice(0, 10);
        entries = [ssn(), apiKey({ fields: { service: "Payments", expires: soon } }), login({ fields: { site: "https://shop.example.com", expires: "2099-01-01" } })];
        const { container } = renderVault();
        fireEvent.click(await screen.findByRole("button", { name: "Expiring soon" }));
        expect(sectionNames(container)).toEqual(["API keys"]);
        fireEvent.click(screen.getByRole("button", { name: "Expiring soon" }));
        expect(sectionNames(container)).toEqual(ALL_SECTIONS);
    });

    it("has no Expiring soon when nothing has a date, and names the kind only in a section of several kinds", async () => {
        entries = [ssn(), apiKey()];
        const { container } = renderVault();
        await screen.findByText("Payments test key");
        await waitFor(() => expect(screen.queryByRole("button", { name: "Expiring soon" })).toBeNull());
        expect(sectionOf(container, "personal").textContent).toContain("Social Security number");
        expect(sectionOf(container, "api-keys").textContent).not.toContain("API key or token");
    });

    it("opens and scrolls to the section the pane is opened on, and takes the request off the pane", async () => {
        const scrolled: string[] = [];
        const scrollIntoView = Element.prototype.scrollIntoView;
        Element.prototype.scrollIntoView = function (this: Element) {
            scrolled.push(this.getAttribute("data-section") ?? "");
        };
        try {
            setBlockMeta({ "vault:section": "activity" });
            renderVault();
            await waitFor(() => expect(toggleOf("Activity").getAttribute("aria-expanded")).toBe("true"));
            await waitFor(() => expect(scrolled).toEqual(["activity"]));
            await waitFor(() => expect(calls("activity")).toHaveLength(1));
            expect(blockMeta()["vault:section"]).toBeNull();
            // Asked for again later (from the Audit, a pin): it scrolls again.
            setBlockMeta((m) => ({ ...m, "vault:section": "cards" }));
            await waitFor(() => expect(scrolled).toEqual(["activity", "cards"]));
            // The default section is a request like any other: opened again after the person folded it.
            fireEvent.click(toggleOf("Personal data"));
            expect(toggleOf("Personal data").getAttribute("aria-expanded")).toBe("false");
            setBlockMeta((m) => ({ ...m, "vault:section": "personal" }));
            await waitFor(() => expect(toggleOf("Personal data").getAttribute("aria-expanded")).toBe("true"));
            await waitFor(() => expect(scrolled).toEqual(["activity", "cards", "personal"]));
            expect(blockMeta()["vault:section"]).toBeNull();
        } finally {
            Element.prototype.scrollIntoView = scrollIntoView;
        }
    });

    it("opens on an entry a link names by its link id, even one made after the list it first saw", async () => {
        // The store may still hold an older list when the pane mounts; the pane's own refresh brings the new entry.
        entries = [ssn(), apiKey({ id: "api-key-new", link_id: "e_0123456789abcdef" })];
        setBlockMeta({ "vault:entry-link": "e_0123456789abcdef" });
        renderVault();
        await waitFor(() => expect(setMeta).toHaveBeenCalledWith({ "vault:section": "api-keys" }));
        expect(blockMeta()["vault:entry-link"]).toBeNull();
    });

    it("holds the linked row in the link's outline, and gives it focus only when the person's own click asked (D10, G13)", async () => {
        entries = [ssn(), apiKey({ id: "api-key-new", link_id: "e_0123456789abcdef" })];
        setBlockMeta({ "vault:entry-link": "e_0123456789abcdef", "deeplink:focus": true });
        const { container } = renderVault();
        const row = await waitFor(() => {
            const el = container.querySelector<HTMLElement>('[data-entry="api-key-new"]');
            expect(el?.classList.contains("deeplink-place-mark")).toBe(true);
            return el!;
        });
        expect(document.activeElement).toBe(row);
        expect(blockMeta()["deeplink:focus"]).toBeNull();
    });

    it("marks the linked row again when a refresh of the list re-creates it, and gives the new row the focus the old one had", async () => {
        entries = [ssn(), apiKey({ id: "api-key-new", link_id: "e_0123456789abcdef" })];
        setBlockMeta({ "vault:entry-link": "e_0123456789abcdef", "deeplink:focus": true });
        const { container } = renderVault();
        const first = await waitFor(() => {
            const el = container.querySelector<HTMLElement>('[data-entry="api-key-new"]');
            expect(el?.classList.contains("deeplink-place-mark")).toBe(true);
            return el!;
        });
        expect(document.activeElement).toBe(first);
        // A list read again (another pane, an agent's change): new objects, so new rows.
        entries = entries.map((e) => ({ ...e }));
        await refreshVault();
        const again = await waitFor(() => {
            const el = container.querySelector<HTMLElement>('[data-entry="api-key-new"]');
            expect(el).not.toBe(first);
            expect(el?.classList.contains("deeplink-place-mark")).toBe(true);
            return el!;
        });
        expect(document.activeElement).toBe(again);
    });

    it("keeps an agent's linked row against the pane's filter: whoever focuses the pane while it is marked focuses the row (#48887)", async () => {
        entries = [ssn(), apiKey({ id: "api-key-new", link_id: "e_0123456789abcdef" })];
        setBlockMeta({ "vault:entry-link": "e_0123456789abcdef" });
        const { container } = render(() => {
            model = new VaultViewModel({ blockId: "vault-block", meta: blockMeta as any, setMeta, isFocused: () => false, visibility } as any);
            return (
                <div data-blockid="vault-block">
                    <VaultView model={model} />
                </div>
            );
        });
        const row = await waitFor(() => {
            const el = container.querySelector<HTMLElement>('[data-entry="api-key-new"]');
            expect(el?.classList.contains("deeplink-place-mark")).toBe(true);
            return el!;
        });
        const filter = container.querySelector<HTMLInputElement>("input[data-pane-focus]");
        expect(filter).not.toBeNull();
        // An agent's open takes no focus by itself.
        expect(document.activeElement).not.toBe(row);
        // The focus manager's pane focus (giveBlockFocus, a view's focus on mount) asks this first.
        expect(focusHeldPlace("vault-block")).toBe(true);
        expect(document.activeElement).toBe(row);
        expect(document.activeElement).not.toBe(filter);
        // The person's next key is theirs: the pane's own first field gets its focus again.
        fireEvent.keyDown(document.body, { key: "a" });
        expect(focusHeldPlace("vault-block")).toBe(false);
    });

    it("leaves the Vault as it is for a link id no entry has, once a fresh list lacks it too", async () => {
        setBlockMeta({ "vault:entry-link": "e_ffffffffffffffff" });
        renderVault();
        await waitFor(() => expect(blockMeta()["vault:entry-link"]).toBeNull());
        expect(setMeta).not.toHaveBeenCalledWith(expect.objectContaining({ "vault:section": expect.anything() }));
    });

    it("shows a linked entry from another Vault when this pane is narrowed to a different one", async () => {
        entries = [ssn(), apiKey({ id: "api-key-new", link_id: "e_0123456789abcdef", vault_id: "work" })];
        vaultInfos = [{ id: "personal", name: "Personal", agents: { mode: "all" }, entries: 1, label: "Personal", sharing: null }, { id: "work", name: "Work", agents: { mode: "all" }, entries: 1, label: "Work", sharing: null }];
        setBlockMeta({ "vault:vault": "personal" });
        const { container } = renderVault();
        await screen.findByText("Alex");
        // The store's vault list must have landed for the narrowing to be the personal Vault.
        await waitFor(() => expect(screen.getByRole("combobox", { name: "Vault" })).toBeTruthy());
        await waitFor(() => expect([...container.querySelectorAll("option")].some((o) => o.textContent?.includes("Work"))).toBe(true));
        expect(container.querySelector('[data-entry="api-key-new"]')).toBeNull();
        setBlockMeta((prev) => ({ ...prev, "vault:entry-link": "e_0123456789abcdef" }));
        await waitFor(() => expect(setMeta).toHaveBeenCalledWith({ "vault:vault": "work" }), { timeout: 3000 });
        await waitFor(() => {
            const el = container.querySelector<HTMLElement>('[data-entry="api-key-new"]');
            expect(el?.classList.contains("deeplink-place-mark")).toBe(true);
        });
    });

    it("clears the list's filter for a linked entry its words would hide, and marks its row", async () => {
        entries = [ssn(), apiKey({ id: "api-key-new", link_id: "e_0123456789abcdef" })];
        const { container } = renderVault();
        await screen.findByText("Payments test key");
        const filter = screen.getByPlaceholderText("Filter the Vault") as HTMLInputElement;
        fireEvent.input(filter, { target: { value: "no such words" } });
        await waitFor(() => expect(container.querySelector('[data-entry="api-key-new"]')).toBeNull());
        setBlockMeta({ "vault:entry-link": "e_0123456789abcdef" });
        await waitFor(() => {
            const el = container.querySelector<HTMLElement>('[data-entry="api-key-new"]');
            expect(el?.classList.contains("deeplink-place-mark")).toBe(true);
        });
        expect(filter.value).toBe("");
    });

    it("has Import, Export and the note in the body, in words in a wide pane and as icons in a narrow one", async () => {
        renderVault();
        await screen.findByText("Alex");
        paneIsWide(900);
        expect(model.narrow()).toBe(false);
        for (const name of ["Import into the Vault", "Export the Vault", "What the Vault may ask you"]) {
            expect(screen.getByRole("button", { name })).toBeInTheDocument();
        }
        expect(screen.getByRole("button", { name: "Export the Vault" }).textContent).toContain("Export");

        paneIsWide(300);
        expect(model.narrow()).toBe(true);
        for (const name of ["Import into the Vault", "Export the Vault", "What the Vault may ask you"]) {
            expect(screen.getByRole("button", { name })).toBeInTheDocument();
        }
        expect(screen.getByRole("button", { name: "Export the Vault" }).textContent?.trim()).toBe("");
        fireEvent.click(screen.getByRole("button", { name: "Export the Vault" }));
        expect(model.transfer()).toBe("export");
    });

    it("saves a new entry through the host, and the typed value doesn't stay in the page", async () => {
        const { container } = renderVault();
        await screen.findByText("Alex");
        fireEvent.click(screen.getByRole("button", { name: "Add to Personal data" }));
        const dialog = await screen.findByRole("dialog");
        const [label] = within(dialog).getAllByRole("textbox");
        fireEvent.input(label, { target: { value: "Sam" } });
        const secret = dialog.querySelector('input[type="password"]') as HTMLInputElement;
        fireEvent.input(secret, { target: { value: "987-65-4321" } });
        fireEvent.click(within(dialog).getByRole("button", { name: "Save to Vault" }));
        await waitFor(() => expect(calls("create")).toHaveLength(1));
        expect(calls("create")[0]).toMatchObject({ kind: "ssn", label: "Sam", parts: { value: "987-65-4321" } });
        await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
        expect(container.innerHTML).not.toContain("987-65-4321");
    });

    it("changes an entry without sending the parts left empty", async () => {
        renderVault();
        await screen.findByText("Alex");
        fireEvent.click(screen.getByRole("button", { name: "Change" }));
        const dialog = await screen.findByRole("dialog");
        expect(within(dialog).getByText("Set. Type to replace it.")).toBeInTheDocument();
        const [label] = within(dialog).getAllByRole("textbox");
        fireEvent.input(label, { target: { value: "Alex (work)" } });
        fireEvent.click(within(dialog).getByRole("button", { name: "Save changes" }));
        await waitFor(() => expect(calls("update")).toHaveLength(1));
        expect(calls("update")[0]).toMatchObject({ id: "ssn-alex", label: "Alex (work)", parts: {}, clear: [] });
    });

    it("deletes after confirming", async () => {
        renderVault();
        await screen.findByText("Alex");
        fireEvent.click(screen.getByRole("button", { name: "Details of Alex" }));
        fireEvent.click(within(document.querySelector<HTMLElement>(".vault-details")!).getByRole("button", { name: "Delete" }));
        // The panel closes before the confirmation opens.
        expect(document.querySelector(".vault-details")).toBeNull();
        const dialog = await screen.findByRole("dialog");
        fireEvent.click(within(dialog).getByRole("button", { name: "Delete" }));
        await waitFor(() => expect(calls("delete")).toEqual([{ id: "ssn-alex" }]));
    });

    it("fills an agent's request with its id, on the request's kind", async () => {
        requests = [{ id: "req-1", agent: "Agent1", agent_uid: "", kind: "api-key", label: "Stripe test key", why: "run the payment tests", requested_ms: Date.now(), block_id: "pane-1", pane: "pane-1", vault: "" }];
        renderVault();
        await screen.findByText("Stripe test key");
        fireEvent.click(screen.getByRole("button", { name: "Fill in" }));
        const dialog = await screen.findByRole("dialog");
        expect(within(dialog).getByText("Agent1 asks for: Stripe test key")).toBeInTheDocument();
        expect(within(dialog).getByText("Why: run the payment tests")).toBeInTheDocument();
        const secret = dialog.querySelector('input[type="password"]') as HTMLInputElement;
        fireEvent.input(secret, { target: { value: "sk_test_123456" } });
        fireEvent.click(within(dialog).getByRole("button", { name: "Save to Vault" }));
        await waitFor(() => expect(calls("create")).toHaveLength(1));
        expect(calls("create")[0]).toMatchObject({ kind: "api-key", label: "Stripe test key", request_id: "req-1" });
        // The list is taken to the request's type, where the new entry appears.
        expect(setMeta).toHaveBeenCalledWith({ "vault:section": "api-keys" });
    });

    it("closes an open Show or copy dialog when the Vault stops being shown (its tab goes to the background)", async () => {
        renderVault();
        fireEvent.click(await screen.findByRole("button", { name: "Show or copy" }));
        expect(await screen.findByRole("dialog")).toBeTruthy();
        // Another tab coming forward makes the Vault's host dormant.
        setVisibility("dormant");
        await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    });

    it("tells srv when it is no longer shown", async () => {
        const { unmount } = renderVault();
        const on = { pane: "vault-block", on: true };
        const off = { pane: "vault-block", on: false };
        await waitFor(() => expect(calls("on_screen")).toEqual([on]));
        unmount();
        await waitFor(() => expect(calls("on_screen")).toEqual([on, off]));
    });

    it("makes one Vault call, not several, when its tab is switched away and back with nothing changed", async () => {
        renderVault();
        await screen.findByText("Alex");
        // The two sections that read on their own when open.
        fireEvent.click(toggleOf("Kept by AgentMux"));
        await waitFor(() => expect(calls("kept")).toHaveLength(1));
        await new Promise((r) => setTimeout(r, 10));
        fireEvent.click(toggleOf("Activity"));
        await waitFor(() => expect(calls("activity")).toHaveLength(1));
        await new Promise((r) => setTimeout(r, 10));
        // Opening the second section reads nothing more of the first.
        expect(calls("kept")).toHaveLength(1);
        await waitFor(() => expect(calls("on_screen")).toHaveLength(1));
        const opsBefore = vault.mock.calls.length;

        // Another tab comes forward and this one returns.
        setVisibility("dormant");
        setVisibility("active");
        await waitFor(() => expect(calls("on_screen").map((c) => c.on)).toEqual([true, false, true]));
        await new Promise((r) => setTimeout(r, 30));

        // The two notes to srv that the Vault is on or off screen are the whole of it: nothing is read again.
        const ops = vault.mock.calls.slice(opsBefore).map((c) => c[0]);
        expect(ops).toEqual(["on_screen", "on_screen"]);
    });

    it("reads again when the tab returns after the Vault changed, or after the read has gone stale", async () => {
        vi.useFakeTimers({ toFake: ["Date"] });
        try {
            renderVault();
            await vi.waitFor(() => expect(calls("list")).toHaveLength(1));
            setVisibility("dormant");
            setVisibility("active");
            await vi.waitFor(() => expect(calls("on_screen")).toHaveLength(3));
            expect(calls("list")).toHaveLength(1);
            // Past the time a read is taken as current.
            setVisibility("dormant");
            vi.setSystemTime(Date.now() + VAULT_FRESH_MS + 1000);
            setVisibility("active");
            await vi.waitFor(() => expect(calls("list")).toHaveLength(2));
        } finally {
            vi.useRealTimers();
        }
    });

    it("sends a quick hide and show in order, one at a time", async () => {
        let release: () => void = () => {};
        const held = new Promise<void>((r) => (release = r));
        const base = vault.getMockImplementation();
        renderVault();
        await waitFor(() => expect(calls("on_screen")).toHaveLength(1));
        // The next note to srv (the hide) is slow to answer: the one after it waits for it. Reading the
        // list again when the Vault reappears is not a note, and isn't held up.
        let slow = true;
        vault.mockImplementation(async (op: string, args?: Record<string, unknown>) => {
            if (op === "on_screen" && slow) {
                slow = false;
                await held;
                return {};
            }
            return base ? base(op, args) : {};
        });
        setVisibility("dormant");
        setVisibility("active");
        await waitFor(() => expect(calls("on_screen").map((c) => c.on)).toEqual([true, false]));
        // The show waits until the hide has answered.
        await new Promise((r) => setTimeout(r, 20));
        expect(calls("on_screen").map((c) => c.on)).toEqual([true, false]);
        release();
        await waitFor(() => expect(calls("on_screen").map((c) => c.on)).toEqual([true, false, true]));
        vault.mockImplementation(base as never);
    });

    it("says what may ask the person until they dismiss it", async () => {
        setPlatform("darwin");
        renderVault();
        const note = await screen.findByRole("note", { name: "What the Vault may ask you" });
        expect(note.textContent).toContain("Always Allow");
        expect(note.textContent).toContain("never asks for administrator rights");
        fireEvent.click(within(note).getByRole("button", { name: "Got it" }));
        expect(blockMeta()["vault:prompts-read"]).toBe(true);
        await waitFor(() => expect(screen.queryByRole("note", { name: "What the Vault may ask you" })).toBeNull());
    });

    it("puts a waiting request above the intro on what the Vault may ask", async () => {
        requests = [{ id: "req-1", agent: "Agent1", agent_uid: "", kind: "api-key", label: "Stripe test key", why: "", requested_ms: Date.now(), block_id: "pane-1", pane: "pane-1", vault: "" }];
        renderVault();
        const asked = await screen.findByText("Stripe test key");
        const note = screen.getByRole("note", { name: "What the Vault may ask you" });
        expect(asked.compareDocumentPosition(note) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    });

    it("warns on macOS before the first save, which creates the key", async () => {
        setPlatform("darwin");
        entries = [];
        const { container } = renderVault();
        // Said once, over the sections, each of which is its head alone.
        await waitFor(() => expect(screen.getAllByText(/Nothing here yet/)).toHaveLength(1));
        expect(sectionNames(container)).toEqual(ALL_SECTIONS);
        expect(container.querySelectorAll(".vault-section--empty")).toHaveLength(5);
        fireEvent.click(screen.getByRole("button", { name: "Add to Personal data" }));
        const dialog = await screen.findByRole("dialog");
        expect(within(dialog).getByText(/macOS asks whether AgentMux may use the keychain/)).toBeInTheDocument();
    });

    it("doesn't warn before a save once the Vault has entries", async () => {
        setPlatform("darwin");
        renderVault();
        await screen.findByText("Alex");
        fireEvent.click(screen.getByRole("button", { name: "Add to Personal data" }));
        const dialog = await screen.findByRole("dialog");
        expect(within(dialog).queryByText(/macOS asks whether AgentMux may use the keychain/)).toBeNull();
    });

    it("lists the sign-ins browser panes saved, by site and masked user name, and says which ones it can't list", async () => {
        keptRows = [{ label: "https://intranet.example.com (Admin)", what: "sign-in for ab*** saved by a browser pane", managed_in: "browser" }];
        try {
            renderVault();
            await screen.findByText("Alex");
            fireEvent.click(toggleOf("Kept by AgentMux"));
            const row = (await screen.findByText("https://intranet.example.com (Admin)")).closest("tr") as HTMLElement;
            expect(row.textContent).toContain("sign-in for ab*** saved by a browser pane");
            expect(row.textContent).toContain("The browser pane that asked for it");
            expect(screen.getByText(/Only sign-ins a browser pane saves from now on are listed/)).toBeInTheDocument();
        } finally {
            keptRows = [];
        }
    });

    it("reads the kept list again each time its section is opened", async () => {
        keptRows = [{ label: "first sign-in", what: "sign-in saved by a browser pane", managed_in: "browser" }];
        try {
            renderVault();
            await screen.findByText("Alex");
            fireEvent.click(toggleOf("Kept by AgentMux"));
            await screen.findByText("first sign-in");
            fireEvent.click(toggleOf("Kept by AgentMux"));
            keptRows = [{ label: "second sign-in", what: "sign-in saved by a browser pane", managed_in: "browser" }];
            fireEvent.click(toggleOf("Kept by AgentMux"));
            await screen.findByText("second sign-in");
            expect(screen.queryByText("first sign-in")).toBeNull();
        } finally {
            keptRows = [];
        }
    });

    it("doesn't say nothing matches over an open Kept by AgentMux section that does", async () => {
        keptRows = [{ label: "wiki sign-in", what: "sign-in saved by a browser pane", managed_in: "browser" }];
        try {
            const { container } = renderVault();
            await screen.findByText("Alex");
            fireEvent.click(toggleOf("Kept by AgentMux"));
            await screen.findByText("wiki sign-in");
            const filter = screen.getByPlaceholderText("Filter the Vault");
            fireEvent.input(filter, { target: { value: "wiki" } });
            expect(sectionNames(container)).toEqual(["Kept by AgentMux"]);
            expect(screen.queryByText("No entry matches.")).toBeNull();
            // Nothing anywhere: the note is back.
            fireEvent.input(filter, { target: { value: "no such thing" } });
            expect(sectionNames(container)).toEqual([]);
            expect(screen.getByText("No entry matches.")).toBeInTheDocument();
        } finally {
            keptRows = [];
        }
    });

    it("dismisses an agent's request through the host", async () => {
        requests = [{ id: "req-2", agent: "Agent1", agent_uid: "", kind: "ssn", label: "Their SSN", why: "", requested_ms: Date.now(), block_id: "pane-1", pane: "pane-1", vault: "" }];
        renderVault();
        await screen.findByText("Their SSN");
        fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
        await waitFor(() => expect(calls("decline_request")).toEqual([{ request_id: "req-2" }]));
    });
});

describe("the request the Requests list marks", () => {
    it("is the one asked for, until a link from another program opens the pane (deep links G4e)", () => {
        const [focus, setFocus] = createSignal("");
        const [reset, setReset] = createSignal<number | undefined>();
        const written: Record<string, unknown>[] = [];
        const [focused, dispose] = createRoot((dispose) => [focusedRequest({ focusAtom: focus, resetAtom: reset, setMeta: (patch) => void written.push(patch) }), dispose] as const);
        setFocus("use-4f2a");
        expect(focused()).toBe("use-4f2a");
        setFocus("");
        expect(focused()).toBe("use-4f2a");
        setReset(1_000);
        expect(focused()).toBe("");
        expect(written).toEqual([{ "vault:focus": null }, { "deeplink:reset": null }]);
        dispose();
    });
});

describe("the Vault pane's changes strip", () => {
    beforeEach(() => {
        requests = [];
        vault.mockClear();
        forgetListRead();
        setMeta.mockClear();
        sizeCallbacks.length = 0;
        vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    });
    afterEach(() => {
        resetPinnedCard();
        cleanup();
        setBlockMeta({});
        pendingChanges = [];
        vaultInfos = [];
        vi.unstubAllGlobals();
    });

    it("takes the person from a change to its row, switching to the entry's own Vault when another is shown", async () => {
        entries = [ssn(), apiKey({ vault_id: "work" })];
        pendingChanges = [
            {
                seq: 1, at: Date.now(), agent: "builder", entry_id: "api-key-payments", entry_label: "Payments test key", kind: "added", action: "imported",
                target: "", reason: "", seen: false, undo: "remove", replaces_yours: false,
            },
        ];
        vaultInfos = [{ id: "personal", name: "Personal", agents: { mode: "all" }, entries: 1, label: "Personal", sharing: null }, { id: "work", name: "Work", agents: { mode: "all" }, entries: 1, label: "Work", sharing: null }];
        setBlockMeta({ "vault:vault": "personal" });
        renderVault();
        fireEvent.click(await screen.findByRole("button", { name: "Review" }));
        fireEvent.click(await screen.findByRole("button", { name: /Show entry/ }));
        await waitFor(() => expect(setMeta).toHaveBeenCalledWith({ "vault:vault": "work" }));
    });
});
