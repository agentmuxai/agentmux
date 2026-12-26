// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** An entry's History dialog: the rows, the Changes and Uses filters, what a missing reason says, and the record's
 *  state (docs/specs/SPEC_VAULT_PARITY_ENTRY_HISTORY_REASONS_AND_IMPORT_2026_11_06.md §6). */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultActivity } from "@/types/rpc/VaultActivity";
import type { VaultChain } from "@/types/rpc/VaultChain";

const row = (over: Partial<VaultActivity>): VaultActivity => ({
    at: Date.now() - 60_000,
    entry_id: "api-key-stripe",
    entry_label: "Stripe",
    actor: "you",
    action: "created",
    target: "",
    outcome: "done",
    seq: 1,
    version: 1,
    actor_kind: "person",
    host: "narko",
    reason: "",
    refs: [],
    is_use: false,
    ...over,
});

const rows: VaultActivity[] = [
    row({ seq: 4, actor: "builder", actor_kind: "agent", action: "ran a command", target: "deploy", version: 2, is_use: true, reason: "ship the fix for task 27968", refs: ["#27968", "https://example.com/pr/1"] }),
    row({ seq: 3, actor: "builder", actor_kind: "agent", action: "rotated", version: 2, reason: "after the leak" }),
    row({ seq: 2, actor: "builder", actor_kind: "agent", action: "revealed", version: 1, is_use: true }),
    row({ seq: 1, actor: "old", actor_kind: "", host: "", action: "copied", version: 0, is_use: true }),
    row({ seq: 5, actor: "builder", actor_kind: "agent", action: "signed in", target: "https://example.com", is_use: true, reason: "test run", refs: [`shot:${"b".repeat(64)}`] }),
    row({ seq: 6, actor: "builder", actor_kind: "agent", action: "signed in", target: "https://example.org", is_use: true, reason: "test run", refs: ["noshot:no picture of the pane: the host returned no image"] }),
];
// A plain function, not a spy: a spy keeps the rejected promise it returned and vitest reports it as the test's own failure.
let shot: (file: string) => Promise<string> = async () => "";
const shotCalls: string[] = [];
const chain = vi.fn<() => Promise<VaultChain>>();
vi.mock("./vault-store", () => ({
    loadHistory: () => Promise.resolve(rows),
    loadChain: () => chain(),
    loadEntryChanges: () => Promise.resolve([]),
    undoChange: () => Promise.resolve({}),
    loadAuditShot: (file: string) => {
        shotCalls.push(file);
        return shot(file);
    },
}));

import { chainNote, historyFilter, VaultHistoryDialog, whyOf } from "./vault-history";

beforeEach(() => {
    shotCalls.length = 0;
    shot = async () => "iVBORw0KGgo=";
});
beforeEach(() => chain.mockReset().mockResolvedValue({ intact: true, checked: 3, before_chain: 1, unchained_after: 0, broken_at: null, head_checked: true, problem: "" }));
afterEach(cleanup);

describe("what a row's reason says", () => {
    it("shows the agent's words, or what their absence means for that row", () => {
        expect(whyOf(rows[0])).toBe("ship the fix for task 27968");
        expect(whyOf(rows[2])).toBe("(no reason given)");
        expect(whyOf(rows[3])).toBe("(before reasons were recorded)");
        expect(whyOf(row({}))).toBe("");
    });

    it("filters changes from uses", () => {
        expect(historyFilter(rows, "all")).toHaveLength(6);
        expect(historyFilter(rows, "uses").map((r) => r.seq)).toEqual([4, 2, 1, 5, 6]);
        expect(historyFilter(rows, "changes").map((r) => r.seq)).toEqual([3]);
    });

    it("says whether the record holds", () => {
        expect(chainNote(undefined)).toBe("");
        expect(chainNote({ intact: true, checked: 3, before_chain: 1, unchained_after: 0, broken_at: null, head_checked: true, problem: "" })).toContain("3 checked; 1 older line was made before checking began");
        expect(chainNote({ intact: true, checked: 2, before_chain: 0, unchained_after: 0, broken_at: null, head_checked: false, problem: "" })).toContain("could not be checked");
        expect(chainNote({ intact: true, checked: 2, before_chain: 0, unchained_after: 2, broken_at: null, head_checked: true, problem: "" })).toContain("2 lines were written without a place in the chain");
        expect(chainNote({ intact: false, checked: 1, before_chain: 0, unchained_after: 0, broken_at: 7, head_checked: true, problem: "this line was changed" })).toBe("The record has been changed: line 7 — this line was changed.");
    });
});

describe("the History dialog", () => {
    it("lists every row with who, what, version and why, and the record's state", async () => {
        render(() => <VaultHistoryDialog entryId="api-key-stripe" label="Stripe" onClose={() => {}} />);
        await waitFor(() => expect(document.querySelectorAll("tr[data-seq]")).toHaveLength(6));
        const first = document.querySelector('tr[data-seq="4"]')!;
        expect(first.textContent).toContain("builder");
        expect(first.textContent).toContain("ran a command");
        expect(first.textContent).toContain("v2");
        expect(first.textContent).toContain("ship the fix for task 27968");
        expect(first.textContent).toContain("#27968 · https://example.com/pr/1");
        expect(document.querySelector('tr[data-seq="1"]')!.textContent).toContain("(before reasons were recorded)");
        await waitFor(() => expect(document.body.textContent).toContain("Each line follows the one before it"));
    });

    it("shows a sign-in's picture in a row of its own under its row when asked, and says why a step has none", async () => {
        render(() => <VaultHistoryDialog entryId="api-key-stripe" label="Stripe" onClose={() => {}} />);
        await waitFor(() => expect(document.querySelectorAll("tr[data-seq]")).toHaveLength(6));
        const withShot = document.querySelector('tr[data-seq="5"]')!;
        expect(withShot.textContent).not.toContain("shot:");
        expect(withShot.querySelector("img")).toBeNull();
        fireEvent.click(withShot.querySelector("button")!);
        const under = () => document.querySelector('tr[data-shot-of="5"]');
        await waitFor(() => expect(under()?.querySelector("img")?.getAttribute("src")).toBe("data:image/png;base64,iVBORw0KGgo="));
        expect(under()).toBe(withShot.nextElementSibling);
        expect(under()!.querySelector("td")!.getAttribute("colspan")).toBe(String(document.querySelectorAll("th").length));
        expect(shotCalls).toEqual([`${"b".repeat(64)}.png`]);
        fireEvent.click(withShot.querySelector("button")!);
        expect(under()).toBeNull();
        const without = document.querySelector('tr[data-seq="6"]')!;
        expect(without.textContent).toContain("No picture: nothing was captured.");
        expect(without.querySelector("button")).toBeNull();
    });

    it("says so when a picture is gone", async () => {
        shot = () => Promise.reject(new Error("the picture is gone or unreadable"));
        render(() => <VaultHistoryDialog entryId="api-key-stripe" label="Stripe" onClose={() => {}} />);
        await waitFor(() => expect(document.querySelectorAll("tr[data-seq]")).toHaveLength(6));
        const row5 = document.querySelector('tr[data-seq="5"]')!;
        fireEvent.click(row5.querySelector("button")!);
        await waitFor(() => expect(document.querySelector('tr[data-shot-of="5"]')?.textContent).toContain("The picture is gone"));
    });

    it("filters to uses and to changes", async () => {
        render(() => <VaultHistoryDialog entryId="api-key-stripe" label="Stripe" onClose={() => {}} />);
        await waitFor(() => expect(document.querySelectorAll("tr[data-seq]")).toHaveLength(6));
        fireEvent.click(screen.getByRole("button", { name: "Uses" }));
        expect(Array.from(document.querySelectorAll("tr[data-seq]")).map((r) => r.getAttribute("data-seq"))).toEqual(["4", "2", "1", "5", "6"]);
        fireEvent.click(screen.getByRole("button", { name: "Changes" }));
        expect(Array.from(document.querySelectorAll("tr[data-seq]")).map((r) => r.getAttribute("data-seq"))).toEqual(["3"]);
    });

    it("warns when the record was changed", async () => {
        chain.mockResolvedValue({ intact: false, checked: 1, before_chain: 0, unchained_after: 0, broken_at: 3, head_checked: true, problem: "this line was changed" });
        render(() => <VaultHistoryDialog entryId="api-key-stripe" label="Stripe" onClose={() => {}} />);
        expect((await screen.findByRole("alert")).textContent).toContain("line 3");
    });
});
