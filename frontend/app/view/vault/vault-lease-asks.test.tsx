// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The person's card for a real account's lease: shown while an agent waits, names what it asks, allows with the limits typed,
// declines, shows why a call failed, and is gone once it lapsed.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultLeaseAsk } from "./vault-store";

const [asks, setAsks] = createSignal<VaultLeaseAsk[]>([]);
const allowLease = vi.fn<(id: string, hours: number, cap: number) => Promise<unknown>>();
const declineLease = vi.fn<(id: string) => Promise<unknown>>();
vi.mock("./vault-store", () => ({
    vaultLeaseAsks: () => asks(),
    allowLease: (id: string, hours: number, cap: number) => allowLease(id, hours, cap),
    declineLease: (id: string) => declineLease(id),
}));

import { VaultLeaseAsks } from "./vault-lease-asks";

const ask = (over: Partial<VaultLeaseAsk> = {}): VaultLeaseAsk => ({
    id: "leasereq-1",
    entry: "login-bank",
    label: "Bank login",
    agent: "Pulp",
    sites: ["https://bank.example.test"],
    reason: "reading the statement",
    asked_at: Date.now(),
    hours: 8,
    cap: 10,
    ...over,
});

describe("the person's card for a real account's lease", () => {
    beforeEach(() => {
        allowLease.mockReset().mockResolvedValue({});
        declineLease.mockReset().mockResolvedValue({});
        setAsks([]);
    });
    afterEach(cleanup);

    it("shows nothing while no agent has asked", () => {
        const { container } = render(() => <VaultLeaseAsks />);
        expect(container.querySelector("[data-section='lease-asks']")).toBeNull();
    });

    it("names the agent, the login, the sites and what the agent says, as text", () => {
        setAsks([ask({ reason: "<b>sign me in</b>" })]);
        render(() => <VaultLeaseAsks />);
        expect(screen.getByText("Let Pulp sign in with Bank login without asking?")).toBeTruthy();
        expect(screen.getByText(/on https:\/\/bank\.example\.test and act as that account/)).toBeTruthy();
        expect(screen.getByText("Pulp says: <b>sign me in</b>")).toBeTruthy();
    });

    it("allows with the card's limits", async () => {
        setAsks([ask()]);
        render(() => <VaultLeaseAsks />);
        fireEvent.click(screen.getByRole("button", { name: "Allow" }));
        await waitFor(() => expect(allowLease).toHaveBeenCalledWith("leasereq-1", 8, 10));
    });

    it("allows with shorter limits the person typed", async () => {
        setAsks([ask()]);
        render(() => <VaultLeaseAsks />);
        const hours = screen.getByLabelText("Hours") as HTMLInputElement;
        fireEvent.input(hours, { target: { value: "2" } });
        fireEvent.blur(hours);
        fireEvent.click(screen.getByRole("button", { name: "Allow" }));
        await waitFor(() => expect(allowLease).toHaveBeenCalledWith("leasereq-1", 2, 10));
    });

    it("keeps the limits the person typed when a refresh brings the same request again", async () => {
        setAsks([ask()]);
        render(() => <VaultLeaseAsks />);
        const hours = screen.getByLabelText("Hours") as HTMLInputElement;
        fireEvent.input(hours, { target: { value: "2" } });
        fireEvent.blur(hours);
        // An unrelated Vault event refreshes the list: the same request arrives as a new object.
        setAsks([ask()]);
        expect((screen.getByLabelText("Hours") as HTMLInputElement).value).toBe("2");
        fireEvent.click(screen.getByRole("button", { name: "Allow" }));
        await waitFor(() => expect(allowLease).toHaveBeenCalledWith("leasereq-1", 2, 10));
    });

    it("declines", async () => {
        setAsks([ask()]);
        render(() => <VaultLeaseAsks />);
        fireEvent.click(screen.getByRole("button", { name: "Decline" }));
        await waitFor(() => expect(declineLease).toHaveBeenCalledWith("leasereq-1"));
        expect(allowLease).not.toHaveBeenCalled();
    });

    it("says why a yes failed, in the card", async () => {
        allowLease.mockRejectedValue(new Error("that request has lapsed or was answered already"));
        setAsks([ask()]);
        render(() => <VaultLeaseAsks />);
        fireEvent.click(screen.getByRole("button", { name: "Allow" }));
        await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("lapsed"));
    });

    it("leaves out a request that waited past its time", () => {
        setAsks([ask({ asked_at: Date.now() - 16 * 60_000 })]);
        const { container } = render(() => <VaultLeaseAsks />);
        expect(container.querySelector("[data-section='lease-asks']")).toBeNull();
    });
});
