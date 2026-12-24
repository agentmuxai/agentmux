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
        choices: [
            { out: ["a"], names: ["maple-laptop"], here: true },
            { out: ["b"], names: ["birch-desktop"], here: false },
        ],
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
        expect(screen.getByRole("button", { name: "This computer leaves" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "birch-desktop leaves" })).toBeTruthy();
        expect(answerQuestion).not.toHaveBeenCalled();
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
