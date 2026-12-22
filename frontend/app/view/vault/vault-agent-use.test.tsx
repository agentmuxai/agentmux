// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The strip of agents that used the Vault (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md
// §5.4): hidden with none, a count and Review, a row per agent with Turn off or Turn back on, and no question to the person.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { AgentUse } from "./vault-store";

let listed: AgentUse[] = [];
const turnAgentOff = vi.fn<(agent: string, entryId?: string) => Promise<unknown>>();
const turnAgentOn = vi.fn<(agent: string, entryId?: string) => Promise<unknown>>();
vi.mock("./vault-store", () => ({
    loadAgentUse: () => Promise.resolve(listed),
    turnAgentOff: (agent: string, entryId?: string) => turnAgentOff(agent, entryId),
    turnAgentOn: (agent: string, entryId?: string) => turnAgentOn(agent, entryId),
}));

import { offCount, usedSentence, VaultAgentUse } from "./vault-agent-use";

const agent = (over: Partial<AgentUse>): AgentUse => ({ agent: "builder", lines: 3, entries: 2, last_at: Date.now() - 120_000, off: false, off_entries: [], ...over });

beforeEach(() => {
    listed = [];
    turnAgentOff.mockReset().mockResolvedValue({});
    turnAgentOn.mockReset().mockResolvedValue({});
});
afterEach(cleanup);

describe("the words", () => {
    it("counts an agent turned off for every entry or for some", () => {
        expect(offCount([agent({}), agent({ off: true }), agent({ off_entries: [{ id: "x", label: "X" }] })])).toBe(2);
        expect(offCount(null)).toBe(0);
    });
    it("says what an agent did, or that it wrote no line", () => {
        expect(usedSentence(agent({ lines: 0, entries: 0 }))).toContain("no lines");
        expect(usedSentence(agent({ lines: 3, entries: 2 }))).toContain("3 lines");
    });
});

describe("the strip", () => {
    it("is hidden while no agent used the Vault", async () => {
        const { container } = render(() => <VaultAgentUse />);
        await Promise.resolve();
        expect(container.querySelector(".vault-changes")).toBeNull();
    });

    it("turns an agent off from its row and shows the list again", async () => {
        listed = [agent({})];
        render(() => <VaultAgentUse />);
        fireEvent.click(await screen.findByRole("button", { name: "Review" }));
        listed = [agent({ off: true })];
        fireEvent.click(await screen.findByRole("button", { name: "Turn off" }));
        await waitFor(() => expect(turnAgentOff).toHaveBeenCalledWith("builder", undefined));
        expect(await screen.findByRole("button", { name: "Turn back on" })).toBeTruthy();
        expect(screen.getByText(/builder is turned off/)).toBeTruthy();
    });

    it("says by the switches that a model route's key is not covered", async () => {
        listed = [agent({})];
        render(() => <VaultAgentUse />);
        fireEvent.click(await screen.findByRole("button", { name: "Review" }));
        expect(screen.getByText(/does not cover a model route's key/)).toBeTruthy();
    });

    it("turns an agent back on for one entry", async () => {
        listed = [agent({ off_entries: [{ id: "api-key-mail", label: "Mail key" }] })];
        render(() => <VaultAgentUse />);
        fireEvent.click(await screen.findByRole("button", { name: "Review" }));
        expect(screen.getByText(/Turned off for Mail key/)).toBeTruthy();
        fireEvent.click(screen.getAllByRole("button", { name: "Turn back on" })[0]);
        await waitFor(() => expect(turnAgentOn).toHaveBeenCalledWith("builder", "api-key-mail"));
    });

    it("shows why a call failed and leaves the row as it was", async () => {
        listed = [agent({})];
        turnAgentOff.mockRejectedValue(new Error("the Vault could not be reached"));
        render(() => <VaultAgentUse />);
        fireEvent.click(await screen.findByRole("button", { name: "Review" }));
        fireEvent.click(await screen.findByRole("button", { name: "Turn off" }));
        expect((await screen.findByRole("alert")).textContent).toContain("could not be reached");
        expect(screen.getByRole("button", { name: "Turn off" })).toBeTruthy();
    });
});
