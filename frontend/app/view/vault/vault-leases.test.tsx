// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Accounts agents can use without asking": no section while nothing holds, what each lease says, and Turn off.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultLease } from "./vault-store";

const [leases, setLeases] = createSignal<VaultLease[]>([]);
const endLease = vi.fn<(id: string) => Promise<unknown>>();
vi.mock("./vault-store", () => ({
    vaultLeases: () => leases(),
    endLease: (id: string) => endLease(id),
}));

import { timeLeft, VaultLeases } from "./vault-leases";

const lease = (over: Partial<VaultLease> = {}): VaultLease => ({
    id: "lease-1",
    entry: "login-test",
    label: "Test account",
    agent: "Pulp",
    test: true,
    sites: ["https://login.example.test"],
    granted_at: Date.now(),
    expires_at: Date.now() + 23 * 3_600_000 + 20 * 60_000,
    cap_per_day: 50,
    used_today: 3,
    used_until: Date.now() + 3_600_000,
    ...over,
});

describe("Accounts agents can use without asking", () => {
    beforeEach(() => {
        endLease.mockReset().mockResolvedValue({});
        setLeases([]);
    });
    afterEach(cleanup);

    it("is not there while no lease holds", () => {
        render(() => <VaultLeases />);
        expect(document.querySelector('[data-section="leases"]')).toBeNull();
    });

    it("says which agent, which login, which site, how long is left and how much of today is used", () => {
        setLeases([lease()]);
        render(() => <VaultLeases />);
        const text = document.querySelector('[data-lease="lease-1"]')?.textContent ?? "";
        for (const part of ["Test account", "Pulp", "https://login.example.test", "23 hours left", "Used 3 of 50 sign-ins today."]) expect(text).toContain(part);
    });

    it("leaves out a lease that has run out, and counts none used once the day of the count is over", () => {
        setLeases([lease({ id: "old", expires_at: Date.now() - 1000 }), lease({ id: "new", used_until: Date.now() - 1000 })]);
        render(() => <VaultLeases />);
        expect(document.querySelector('[data-lease="old"]')).toBeNull();
        expect(document.querySelector('[data-lease="new"]')?.textContent).toContain("Used 0 of 50 sign-ins today.");
    });

    it("turns a lease off with its id", async () => {
        setLeases([lease()]);
        render(() => <VaultLeases />);
        fireEvent.click(screen.getByRole("button", { name: "Turn off Pulp's use of Test account" }));
        await waitFor(() => expect(endLease).toHaveBeenCalledWith("lease-1"));
    });

    describe("where keyboard focus goes when a lease turns off", () => {
        const offButton = (id: string) => document.querySelector<HTMLElement>(`[data-lease="${id}"] button`)!;
        const turnOff = async (id: string) => {
            // The list drops the lease once the host has ended it, as the live list does.
            endLease.mockImplementation(async (gone) => setLeases(leases().filter((l) => l.id !== gone)));
            offButton(id).focus();
            fireEvent.click(offButton(id));
            await waitFor(() => expect(document.querySelector(`[data-lease="${id}"]`)).toBeNull());
        };

        it("lands on the next lease's Turn off", async () => {
            setLeases([lease({ id: "a" }), lease({ id: "b" }), lease({ id: "c" })]);
            render(() => <VaultLeases />);
            await turnOff("a");
            await waitFor(() => expect(document.activeElement).toBe(offButton("b")));
        });

        it("lands on the one before when it was the last", async () => {
            setLeases([lease({ id: "a" }), lease({ id: "b" })]);
            render(() => <VaultLeases />);
            await turnOff("b");
            await waitFor(() => expect(document.activeElement).toBe(offButton("a")));
        });

        it("lands on the pane's first control when the whole section goes", async () => {
            setLeases([lease({ id: "only" })]);
            render(() => (
                <div class="vault-scroll">
                    <button data-first>first</button>
                    <VaultLeases />
                </div>
            ));
            await turnOff("only");
            await waitFor(() => expect(document.activeElement).toBe(document.querySelector("[data-first]")));
        });

        it("leaves focus alone when the turn off fails", async () => {
            setLeases([lease({ id: "a" }), lease({ id: "b" })]);
            render(() => <VaultLeases />);
            endLease.mockRejectedValue(new Error("no"));
            offButton("a").focus();
            fireEvent.click(offButton("a"));
            await waitFor(() => expect(document.querySelector('[role="alert"]')).not.toBeNull());
            setLeases([lease({ id: "b" })]);
            await Promise.resolve();
            expect(document.activeElement).not.toBe(offButton("b"));
        });
    });

    it("counts the time left in the largest whole unit", () => {
        const now = 1_000_000_000;
        expect(timeLeft(now + 30 * 60_000, now)).toBe("30 minutes left");
        expect(timeLeft(now + 90_000, now)).toBe("2 minutes left");
        expect(timeLeft(now + 5 * 3_600_000, now)).toBe("5 hours left");
        expect(timeLeft(now + 72 * 3_600_000, now)).toBe("3 days left");
        expect(timeLeft(now - 1, now)).toBe("1 minute left");
    });
});
