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

    it("counts the time left in the largest whole unit", () => {
        const now = 1_000_000_000;
        expect(timeLeft(now + 30 * 60_000, now)).toBe("30 minutes left");
        expect(timeLeft(now + 90_000, now)).toBe("2 minutes left");
        expect(timeLeft(now + 5 * 3_600_000, now)).toBe("5 hours left");
        expect(timeLeft(now + 72 * 3_600_000, now)).toBe("3 days left");
        expect(timeLeft(now - 1, now)).toBe("1 minute left");
    });
});
