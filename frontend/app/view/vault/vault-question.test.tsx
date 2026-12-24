// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The card that asks which computer leaves a shared Vault the computers disagree about, and what it says afterwards. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultInfo } from "@/types/rpc/VaultInfo";
import type { VaultSharing } from "@/types/rpc/VaultSharing";

const answerQuestion = vi.fn<(id: string, asked: string[], out: string[]) => Promise<unknown>>();
vi.mock("./vault-store", () => ({ answerQuestion: (id: string, asked: string[], out: string[]) => answerQuestion(id, asked, out) }));

import { VaultQuestion } from "./vault-question";

const vault: VaultInfo = { id: "vault-w", name: "Work", agents: { mode: "all" }, entries: 2, label: "Work", sharing: null };
const sharing: VaultSharing = { tier: "lan", role: "origin", from: "", joins: [], machines: [], removed: false, rejoining: false };
const asking: VaultSharing = {
    ...sharing,
    question: {
        asked: ["a", "b"],
        computers: [
            { id: "a", name: "maple-laptop", here: true, by: ["birch-desktop"], heard_at: 1_800_000_000_000 },
            { id: "b", name: "birch-desktop", here: false, by: ["maple-laptop"], heard_at: 0 },
        ],
        choices: [{ out: ["b"], names: ["birch-desktop"] }],
    },
};

beforeEach(() => answerQuestion.mockReset().mockResolvedValue({}));
afterEach(cleanup);

describe("which computer leaves", () => {
    it("names both, picks neither, warns what the one that leaves keeps, and is the person's to answer", () => {
        const { container } = render(() => <VaultQuestion vault={vault} sharing={asking} />);
        const card = container.querySelector("[data-operator-only][data-operator-item]")!;
        for (const said of ["maple-laptop", "birch-desktop", "change the values that matter", "each of your computers"]) {
            expect(card.textContent).toContain(said);
        }
        expect(screen.queryByRole("button", { name: "This computer leaves" })).toBeNull();
        expect(screen.getByRole("button", { name: "birch-desktop leaves" })).toBeTruthy();
        expect(answerQuestion).not.toHaveBeenCalled();
    });

    it("says how to take this computer out, which is not one of the answers", () => {
        const maker = render(() => <VaultQuestion vault={vault} sharing={asking} />);
        expect(maker.container.textContent).toContain("To take this computer out, turn sharing off here.");
        maker.unmount();
        const copy = render(() => <VaultQuestion vault={vault} sharing={{ ...asking, role: "replica" }} />);
        expect(copy.container.textContent).toContain("To take this computer out, choose Stop syncing on this computer.");
    });

    it("names everyone who would leave with an answer", () => {
        const question = { ...asking.question!, choices: [{ out: ["b"], names: ["birch-desktop", "cedar-mini"] }] };
        render(() => <VaultQuestion vault={vault} sharing={{ ...asking, question }} />);
        expect(screen.getByRole("button", { name: "All of these leave: birch-desktop, cedar-mini" })).toBeTruthy();
    });

    it("says, with two computers, that the one answered out may still ask, and what to do there", () => {
        for (const [maker, there] of [[false, "choose Stop syncing there"], [true, "turn sharing off there"]] as const) {
            const answered = { ...sharing, answered: { waiting: [], differing: [], may_ask: { machine: "birch-desktop", maker } } };
            const { container, unmount } = render(() => <VaultQuestion vault={vault} sharing={answered} />);
            expect(container.textContent).toContain(`birch-desktop may still ask which computer leaves. If it is the one to go, ${there}.`);
            unmount();
        }
    });

    it("sends the choice only after it is confirmed", async () => {
        render(() => <VaultQuestion vault={vault} sharing={asking} />);
        fireEvent.click(screen.getByRole("button", { name: "birch-desktop leaves" }));
        expect(answerQuestion).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Remove" }));
        await waitFor(() => expect(answerQuestion).toHaveBeenCalledWith("vault-w", ["a", "b"], ["b"]));
    });

    it("says afterwards who has still to answer, and who answered differently", () => {
        const answered: VaultSharing = { ...sharing, answered: { waiting: ["cedar-mini"], differing: [{ machine: "birch-desktop", left_here: true }] } };
        const { container } = render(() => <VaultQuestion vault={vault} sharing={answered} />);
        expect(container.textContent).toContain("Still to answer on: cedar-mini");
        expect(container.textContent).toContain("birch-desktop answered differently: there, this computer has left");
    });

    it("shows nothing when there is nothing to ask or say", () => {
        const { container } = render(() => <VaultQuestion vault={vault} sharing={sharing} />);
        expect(container.textContent).toBe("");
    });
});
