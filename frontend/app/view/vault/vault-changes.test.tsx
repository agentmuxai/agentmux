// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The strip of changes by agents (docs/specs/SPEC_VAULT_AGENT_ADDS_AND_EDITS_WITHOUT_ASKING_2026_11_25.md §5): a count that
// hides at zero, rows with proposals and replaced values first, Undo, Seen, Accept and Dismiss, the agent's words as text,
// and nothing that opens a modal.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentChange } from "@/types/rpc/AgentChange";

const [changes, setChanges] = createSignal<AgentChange[]>([]);
const markChangeSeen = vi.fn<(seq: number) => Promise<unknown>>();
const markAllChangesSeen = vi.fn<() => Promise<unknown>>();
const undoChange = vi.fn<(seq: number) => Promise<unknown>>();
const acceptProposal = vi.fn<(id: string, field: string, at: number) => Promise<unknown>>();
const dismissProposal = vi.fn<(id: string, field: string, at: number) => Promise<unknown>>();
vi.mock("./vault-store", () => ({
    vaultChanges: () => changes(),
    markChangeSeen: (seq: number) => markChangeSeen(seq),
    markAllChangesSeen: () => markAllChangesSeen(),
    undoChange: (seq: number) => undoChange(seq),
    acceptProposal: (id: string, field: string, at: number) => acceptProposal(id, field, at),
    dismissProposal: (id: string, field: string, at: number) => dismissProposal(id, field, at),
}));

import { changesWords, markOf, needsWords, othersOf, proposalsOf, proposalWaiting, VaultChangesStrip } from "./vault-changes";

const change = (over: Partial<AgentChange>): AgentChange => ({
    seq: 1,
    at: Date.now() - 120_000,
    agent: "builder",
    entry_id: "api-key-mail",
    entry_label: "Mail key",
    kind: "added",
    action: "imported",
    target: "",
    reason: "copy the mail key for task 31030",
    seen: false,
    undo: "remove",
    replaces_yours: false,
    ...over,
});

const proposal = change({
    seq: 3,
    entry_id: "login-intranet",
    entry_label: "Intranet",
    kind: "proposal",
    action: "proposed a change",
    target: "field site",
    undo: "",
    proposal: { field: "site", at: 1700000000000, value: "https://intranet2.example.com", current: "https://intranet.example.com", pane: "" },
});
const replaced = change({ seq: 2, kind: "new value", action: "captured", entry_label: "GitHub", entry_id: "api-key-github", undo: "restore value", replaces_yours: true });
const added = change({ seq: 1 });

describe("Changes by agents", () => {
    beforeEach(() => {
        for (const f of [markChangeSeen, markAllChangesSeen, undoChange, acceptProposal, dismissProposal]) f.mockReset().mockResolvedValue({});
        setChanges([]);
    });
    afterEach(cleanup);

    it("marks each row whose buttons answer as the person's own, and not the strip", () => {
        setChanges([proposal, replaced, added, change({ seq: 4, kind: "changed details", undo: "" })]);
        render(() => <VaultChangesStrip />);
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        const row = (seq: number) => document.querySelector(`.vault-change[data-seq="${seq}"]`)!;
        for (const seq of [1, 2, 3]) {
            expect(row(seq).hasAttribute("data-operator-only"), `row ${seq}`).toBe(true);
            // Holds nothing else in the pane back.
            expect(row(seq).hasAttribute("data-operator-item")).toBe(true);
        }
        // Seen only takes the line away.
        expect(row(4).hasAttribute("data-operator-only")).toBe(false);
        expect(document.querySelector(".vault-changes")!.hasAttribute("data-operator-only")).toBe(false);
    });

    it("shows nothing at all while there is nothing to look at", () => {
        render(() => <VaultChangesStrip />);
        expect(document.querySelector(".vault-changes")).toBeNull();
    });

    it("says how many changes wait, and opens the list behind Review, with no modal", async () => {
        setChanges([added]);
        render(() => <VaultChangesStrip />);
        expect(screen.getByRole("status").textContent).toContain("1 change by an agent");
        expect(document.querySelector(".vault-change")).toBeNull();
        // Seen all is on the bar, not behind Review.
        expect(screen.getByRole("button", { name: "Seen all" })).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        const row = await waitFor(() => document.querySelector<HTMLElement>('[data-seq="1"]')!);
        expect(row.textContent).toContain("builder added Mail key");
        expect(document.querySelector('[role="dialog"], [aria-modal="true"]')).toBeNull();
        expect(changesWords(3)).toBe("changes by agents");
        expect(needsWords(2)).toBe("proposals need your answer");
    });

    it("opens on the proposals waiting, apart from the other changes, with no click", () => {
        setChanges([added, proposal, replaced]);
        render(() => <VaultChangesStrip />);
        const bar = screen.getByRole("status").textContent ?? "";
        expect(bar).toContain("1 proposal needs your answer");
        expect(bar).toContain("2 changes by agents");
        expect(document.querySelector(".vault-changes")?.getAttribute("data-tone")).toBe("needs");
        const rows = [...document.querySelectorAll<HTMLElement>(".vault-changes__proposals .vault-change")];
        expect(rows.map((r) => r.dataset.seq)).toEqual(["3"]);
        // The other changes wait behind Review.
        expect(document.querySelector('[data-seq="1"]')).toBeNull();
        // The before and after is shown for the eye and hidden from a screen reader, which has the sentence.
        const diff = rows[0].querySelector(".vault-change__diff")!;
        expect(diff.textContent).toBe("https://intranet.example.com→https://intranet2.example.com");
        expect(diff.getAttribute("aria-hidden")).toBe("true");
    });

    it("is in the accent tone while only plain changes wait", () => {
        setChanges([added]);
        render(() => <VaultChangesStrip />);
        expect(document.querySelector(".vault-changes")?.getAttribute("data-tone")).toBe("info");
        expect(screen.getByRole("status").textContent).not.toContain("proposal");
    });

    it("lists the proposals oldest first, two open and the rest behind Show more", () => {
        const at = (n: number) => proposal.proposal && { ...proposal.proposal, at: 1700000000000 + n };
        const mk = (seq: number, n: number) => change({ ...proposal, seq, entry_id: `login-${seq}`, entry_label: `Login ${seq}`, proposal: at(n) });
        setChanges([mk(10, 3), mk(11, 1), mk(12, 2), mk(13, 4)]);
        render(() => <VaultChangesStrip />);
        const seqs = () => [...document.querySelectorAll<HTMLElement>(".vault-changes__proposals .vault-change")].map((r) => r.dataset.seq);
        expect(seqs()).toEqual(["11", "12"]);
        expect(screen.getByRole("status").textContent).toContain("4 proposals need your answer");
        fireEvent.click(screen.getByRole("button", { name: "Show 2 more" }));
        expect(seqs()).toEqual(["11", "12", "10", "13"]);
        fireEvent.click(screen.getByRole("button", { name: "Show fewer" }));
        expect(seqs()).toEqual(["11", "12"]);
    });

    it("says which entries have a proposal waiting, so their rows can", () => {
        expect(proposalWaiting("login-intranet", [proposal, added])).toBe(true);
        expect(proposalWaiting("api-key-mail", [proposal, added])).toBe(false);
        expect(proposalsOf([added, proposal]).map((c) => c.seq)).toEqual([3]);
        expect(othersOf([added, proposal]).map((c) => c.seq)).toEqual([1]);
    });

    it("takes the person to an entry's row from its change", async () => {
        setChanges([proposal, added]);
        const show = vi.fn();
        render(() => <VaultChangesStrip onShowEntry={show} />);
        fireEvent.click(screen.getByRole("button", { name: "Show entry: Intranet" }));
        expect(show).toHaveBeenCalledWith("login-intranet");
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        fireEvent.click(await screen.findByRole("button", { name: "Show entry: Mail key" }));
        expect(show).toHaveBeenLastCalledWith("api-key-mail");
    });

    it("lists a proposal and a replaced value of an entry you made first, each saying what it would do", async () => {
        setChanges([proposal, replaced, added]);
        render(() => <VaultChangesStrip />);
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        const rows = await waitFor(() => {
            const all = [...document.querySelectorAll<HTMLElement>(".vault-change")];
            if (all.length !== 3) throw new Error("not yet");
            return all;
        });
        expect(rows.map((r) => r.dataset.seq)).toEqual(["3", "2", "1"]);
        expect(rows[0].textContent).toContain("wants to change the site of Intranet to \"https://intranet2.example.com");
        expect(rows[0].textContent).toContain("keeps working at \"https://intranet.example.com\" until you accept");
        expect(rows[1].textContent).toContain("replaced the value of GitHub, an entry you made");
        expect(rows[0].hasAttribute("data-first") && rows[1].hasAttribute("data-first") && !rows[2].hasAttribute("data-first")).toBe(true);
    });

    it("says in words what is wrong with a proposed site, in the row, outside what is hidden from a screen reader", () => {
        const odd = { ...proposal.proposal!, value: "http://xn--cme-bank-06g.example", current: "https://acme-bank.example" };
        setChanges([change({ ...proposal, proposal: odd })]);
        render(() => <VaultChangesStrip />);
        const row = document.querySelector<HTMLElement>(".vault-change")!;
        const said = row.querySelector<HTMLElement>("[data-testid='vault-origin-warnings']")!;
        expect(said.closest("[aria-hidden='true']")).toBeNull();
        expect(said.textContent).toContain("Warning: Not https");
        expect(said.textContent).toContain("Warning: The name uses letters from another alphabet. Its address is written as xn--cme-bank-06g.example");
        expect(row.textContent).toContain("to \"http://xn--cme-bank-06g.example\". It keeps");
    });

    it("has no warning for a proposed site that is fine, or for a field that is not a site", () => {
        setChanges([proposal, change({ ...proposal, seq: 9, entry_id: "login-b", proposal: { ...proposal.proposal!, field: "realm", value: "http://x", current: "" } })]);
        render(() => <VaultChangesStrip />);
        expect(document.querySelector("[data-testid='vault-origin-warnings']")).toBeNull();
    });

    it("gives a proposal Accept and Dismiss and no Undo, and the others Undo and Seen", async () => {
        setChanges([proposal, replaced]);
        render(() => <VaultChangesStrip />);
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        const [p, r] = await waitFor(() => {
            const all = [...document.querySelectorAll<HTMLElement>(".vault-change")];
            if (all.length !== 2) throw new Error("not yet");
            return all;
        });
        const names = (row: HTMLElement) => [...row.querySelectorAll("button")].map((b) => b.textContent);
        expect(names(p)).toEqual(["Accept", "Dismiss"]);
        expect(names(r)).toEqual(["Undo", "Seen"]);
        fireEvent.click(screen.getByRole("button", { name: "Accept" }));
        await waitFor(() => expect(acceptProposal).toHaveBeenCalledWith("login-intranet", "site", 1700000000000));
        await waitFor(() => expect((screen.getByRole("button", { name: "Dismiss" }) as HTMLButtonElement).disabled).toBe(false));
        fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
        await waitFor(() => expect(dismissProposal).toHaveBeenCalledWith("login-intranet", "site", 1700000000000));
        await waitFor(() => expect((screen.getByRole("button", { name: "Undo" }) as HTMLButtonElement).disabled).toBe(false));
        fireEvent.click(screen.getByRole("button", { name: "Undo" }));
        await waitFor(() => expect(undoChange).toHaveBeenCalledWith(2));
        await waitFor(() => expect((screen.getByRole("button", { name: "Seen" }) as HTMLButtonElement).disabled).toBe(false));
        fireEvent.click(screen.getByRole("button", { name: "Seen" }));
        await waitFor(() => expect(markChangeSeen).toHaveBeenCalledWith(2));
    });

    it("confirms the removal of an added entry in its row before it is made", async () => {
        setChanges([added]);
        render(() => <VaultChangesStrip />);
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
        expect(undoChange).not.toHaveBeenCalled();
        expect(screen.getByRole("group", { name: /Remove Mail key\?/ })).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Keep it" }));
        expect(undoChange).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Undo" }));
        fireEvent.click(screen.getByRole("button", { name: "Remove it" }));
        await waitFor(() => expect(undoChange).toHaveBeenCalledWith(1));
    });

    it("shows an agent's reason as text, quoted, whatever markup it holds", async () => {
        setChanges([change({ reason: '<img src=x onerror="alert(1)"> **bold** [click](https://evil.example)' })]);
        render(() => <VaultChangesStrip />);
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        const quoted = await waitFor(() => document.querySelector<HTMLElement>(".vault-change__reason q")!);
        expect(quoted.textContent).toBe('<img src=x onerror="alert(1)"> **bold** [click](https://evil.example)');
        expect(document.querySelector(".vault-change img, .vault-change a, .vault-change strong")).toBeNull();
    });

    it("Seen all asks once and says why when it fails", async () => {
        setChanges([added, replaced]);
        markAllChangesSeen.mockRejectedValue(new Error("the Vault is busy"));
        render(() => <VaultChangesStrip />);
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        fireEvent.click(await screen.findByRole("button", { name: "Seen all" }));
        expect((await screen.findByRole("alert")).textContent).toContain("the Vault is busy");
        expect(markAllChangesSeen).toHaveBeenCalledTimes(1);
    });

    it("marks an entry's row new, or changed by the agent, until it is seen", () => {
        expect(markOf("api-key-mail", [added])).toBe("new");
        expect(markOf("api-key-github", [replaced])).toBe("changed by builder");
        expect(markOf("api-key-other", [added, replaced])).toBeNull();
        expect(markOf("login-intranet", [proposal])).toBeNull();
    });

    it("tells the person an agent archived an entry, with Undo and no way to show the entry that is gone from the list", async () => {
        setChanges([change({ seq: 9, kind: "archived", action: "archived", undo: "restore archived", entry_label: "Old staging", reason: "dead test login left from task 31020" })]);
        undoChange.mockResolvedValue(undefined);
        render(() => <VaultChangesStrip onShowEntry={() => {}} />);
        fireEvent.click(screen.getByRole("button", { name: "Review" }));
        const row = await waitFor(() => document.querySelector<HTMLElement>(".vault-change[data-kind='archived']")!);
        expect(row.textContent).toContain("builder archived Old staging. It is kept 30 days; Undo puts it back.");
        expect(row.textContent).toContain("dead test login left from task 31020");
        expect(screen.queryByRole("button", { name: /Show entry/ })).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Undo" }));
        await waitFor(() => expect(undoChange).toHaveBeenCalledWith(9));
    });
});
