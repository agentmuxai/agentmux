// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's proposal to change where a login is offered is a card in the pane that asked: drawn from srv's record (the pane is in it),
 * the agent's words cut, Accept and Dismiss naming the proposal by its time, and gone when srv's list no longer has it. Made-up entries.
 */
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentChange } from "@/types/rpc/AgentChange";

const [changes, setChanges] = createSignal<AgentChange[]>([]);
const accept = vi.fn(async () => {});
const dismiss = vi.fn(async () => {});
vi.mock("@/app/view/vault/vault-store", () => ({
    vaultChanges: () => changes(),
    vaultAvailable: () => true,
    followVault: () => {},
    refreshChanges: async () => {},
    acceptProposal: (...a: unknown[]) => accept(...(a as [])),
    dismissProposal: (...a: unknown[]) => dismiss(...(a as [])),
}));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/notification/waiting-for-you", () => ({ startWaitingForYou: () => {}, endWaitingForYou: () => {} }));
vi.mock("@/app/store/global", () => ({ MOS: { getMuxObjectAtom: () => () => ({ oid: "p" }) } }));

import { paneRequests } from "@/app/store/pane-requests";
import { __resetVaultProposalCards, ProposalCard, startVaultProposalCards } from "./vault-proposal-cards";

function proposal(over: Partial<AgentChange> = {}, at = 1000, pane = "pane-1"): AgentChange {
    return {
        seq: 1,
        at,
        agent: "builder",
        entry_id: "login-example",
        entry_label: "Example sign-in",
        kind: "proposal",
        action: "proposed a change",
        target: "field site",
        reason: "the site moved to a new address",
        seen: false,
        undo: "",
        replaces_yours: false,
        proposal: { field: "site", at, value: "https://new.example.com", current: "https://old.example.com", pane },
        ...over,
    };
}

const cardOf = (pane = "pane-1") => paneRequests.of(pane).find((c) => c.source === "vault-proposal");

// One follower for the whole file: each start would add another that pushes its own card for the same proposal.
beforeAll(() => {
    __resetVaultProposalCards();
    startVaultProposalCards();
});

beforeEach(() => {
    accept.mockClear();
    dismiss.mockClear();
    setChanges([]);
});

afterEach(() => {
    cleanup();
    for (const p of ["pane-1", "pane-2"]) for (const c of paneRequests.of(p)) paneRequests.close(c.id);
});

describe("the proposal card in the asking agent's pane", () => {
    it("is one card in the pane the proposal names, and none for a proposal that names no pane", () => {
        setChanges([proposal(), proposal({ entry_id: "login-other", proposal: { field: "site", at: 5, value: "x", current: "y", pane: "" } }, 5)]);
        expect(cardOf()).toBeTruthy();
        expect(paneRequests.of("pane-1").filter((c) => c.source === "vault-proposal").length).toBe(1);
    });

    it("says who asks, what the place is now and what it would be, the agent's reason, and offers the two answers", () => {
        const c = proposal();
        render(() => <ProposalCard change={c} close={() => {}} />);
        expect(screen.getByRole("region").getAttribute("aria-label")).toBe("builder asks to change the site of Example sign-in");
        expect(screen.getByTestId("vault-proposal-now").textContent).toContain("https://old.example.com");
        expect(screen.getByTestId("vault-proposal-after").textContent).toContain("https://new.example.com");
        expect(screen.getByTestId("vault-proposal-reason").textContent).toContain("the site moved to a new address");
        expect(screen.getByTestId("vault-proposal-accept")).toBeTruthy();
        expect(screen.getByTestId("vault-proposal-dismiss")).toBeTruthy();
    });

    it("cuts an agent's long words, the whole of them in the tooltip", () => {
        const long = "x".repeat(300);
        render(() => <ProposalCard change={proposal({ reason: long, entry_label: long, agent: long })} close={() => {}} />);
        const reason = screen.getByTestId("vault-proposal-reason").textContent ?? "";
        expect(reason.length).toBeLessThan(260);
        expect((screen.getByRole("region").getAttribute("aria-label") ?? "").length).toBeLessThan(220);
    });

    it("shows a proposed site whole, however long, and cuts none of it", () => {
        const long = `https://${"a-very-long-name.".repeat(20)}example.com/sign-in`;
        render(() => <ProposalCard change={proposal({ proposal: { field: "site", at: 1, value: long, current: "https://old.example.com", pane: "pane-1" } })} close={() => {}} />);
        expect(screen.getByTestId("vault-proposal-after").textContent).toContain(long);
        expect(screen.getByTestId("vault-proposal-after").textContent).not.toContain("…");
    });

    it("says in words what is wrong with a proposed site, and nothing when nothing is", () => {
        const asked = (value: string, current = "https://old.example.com") => proposal({ proposal: { field: "site", at: 1, value, current, pane: "pane-1" } });
        render(() => <ProposalCard change={asked("https://new.example.com")} close={() => {}} />);
        expect(screen.queryByTestId("vault-origin-warnings")).toBeNull();
        cleanup();
        render(() => <ProposalCard change={asked("http://new.example.com")} close={() => {}} />);
        expect(screen.getByTestId("vault-origin-warnings").textContent).toContain("Warning: Not https");
        cleanup();
        render(() => <ProposalCard change={asked("https://xn--cme-bank-06g.example")} close={() => {}} />);
        const idn = screen.getByTestId("vault-origin-warnings").textContent ?? "";
        expect(idn).toContain("Warning: The name uses letters from another alphabet. Its address is written as xn--cme-bank-06g.example");
        cleanup();
        render(() => <ProposalCard change={asked("https://olb.example.com")} close={() => {}} />);
        expect(screen.queryByTestId("vault-origin-warnings")).toBeNull();
        cleanup();
        render(() => <ProposalCard change={asked("https://0ld.example.com", "https://old.example.com")} close={() => {}} />);
        expect(screen.getByTestId("vault-origin-warnings").textContent).toContain("Warning: It looks almost like the login's own site, old.example.com, but it is a different address.");
    });

    it("checks only a site: a realm or a proxy is the agent's words, cut like any", () => {
        render(() => <ProposalCard change={proposal({ proposal: { field: "realm", at: 1, value: "http://not-a-site", current: "", pane: "pane-1" } })} close={() => {}} />);
        expect(screen.queryByTestId("vault-origin-warnings")).toBeNull();
        expect(screen.queryByTestId("vault-origin")).toBeNull();
    });

    it("answers Accept and Dismiss by the entry, the field and the time of the proposal that was shown", async () => {
        const close = vi.fn();
        render(() => <ProposalCard change={proposal({}, 4242)} close={close} />);
        fireEvent.click(screen.getByTestId("vault-proposal-accept"));
        await waitFor(() => expect(accept).toHaveBeenCalledWith("login-example", "site", 4242));
        await waitFor(() => expect(close).toHaveBeenCalled());
        // The answered card stays busy until srv drops it, so Dismiss is tried on a card of its own.
        cleanup();
        render(() => <ProposalCard change={proposal({}, 4242)} close={close} />);
        fireEvent.click(screen.getByTestId("vault-proposal-dismiss"));
        await waitFor(() => expect(dismiss).toHaveBeenCalledWith("login-example", "site", 4242));
    });

    it("goes when srv's list no longer has the proposal, and a newer proposal for the same field is a new card", () => {
        setChanges([proposal({}, 1000)]);
        const first = cardOf();
        expect(first).toBeTruthy();
        setChanges([proposal({}, 2000)]);
        const second = cardOf();
        expect(second).toBeTruthy();
        expect(second?.id).not.toBe(first?.id);
        expect(paneRequests.of("pane-1").filter((c) => c.source === "vault-proposal").length).toBe(1);
        setChanges([]);
        expect(cardOf()).toBeUndefined();
    });

    it("is drawn only for the operator: an agent's click or keys reach none of it", () => {
        setChanges([proposal()]);
        expect(cardOf()?.operatorOnly).toBe(true);
    });
});
