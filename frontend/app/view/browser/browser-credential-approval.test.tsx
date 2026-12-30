// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const harness = vi.hoisted(() => {
    const decide = vi.fn((_id: string, _approve: boolean) => Promise.resolve());
    const row = {
        approval_id: "ap-1",
        block_id: "blk",
        origin: "https://pulse.example",
        realm: "Secure Area",
        is_proxy: false,
        masked_username: "al***",
        first_use: false,
        extra_site: false,
        saved_site: "",
    };
    const listeners = new Map<string, (payload: unknown) => void>();
    return { decide, row, listeners, pending: vi.fn(() => Promise.resolve([row])) };
});

vi.mock("@/util/app-api", () => ({
    getApi: () => ({
        listen: (event: string, cb: (payload: unknown) => void) => {
            harness.listeners.set(event, cb);
            return Promise.resolve(() => {});
        },
        approvals: {
            decideCredential: (id: string, approve: boolean) => harness.decide(id, approve),
            pendingCredential: () => harness.pending(),
        },
    }),
}));

import { BrowserCredentialApproval } from "./browser-credential-approval";

afterEach(() => {
    cleanup();
    harness.decide.mockClear();
});

describe("BrowserCredentialApproval", () => {
    it("draws the question inside the pane, marked so an agent cannot press it", async () => {
        const { container } = render(() => <BrowserCredentialApproval blockId="blk" />);
        expect(await screen.findByText(/says: Secure Area/)).toBeTruthy();
        const panel = container.querySelector("[data-operator-only]");
        expect(panel).toBeTruthy();
        expect(panel?.textContent).toContain("https://pulse.example");
        expect(panel?.textContent).toContain("al***");
        expect(screen.getByRole("button", { name: "Deny" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Approve" })).toBeTruthy();
        expect(container.querySelector(".credential-approval-window")).toBeNull();
    });

    it("names the site a sign-in is saved for when the pane's site is one of its other sites", async () => {
        harness.pending.mockResolvedValueOnce([{ ...harness.row, first_use: true, extra_site: true, saved_site: "https://sso.pulse.example" }]);
        const { container } = render(() => <BrowserCredentialApproval blockId="blk" />);
        await screen.findByRole("button", { name: "Allow once" });
        expect(container.querySelector("[data-operator-only]")?.textContent).toContain("saved for https://sso.pulse.example: al***");
    });

    it("denies from Escape", async () => {
        render(() => <BrowserCredentialApproval blockId="blk" />);
        await screen.findByRole("button", { name: "Deny" });
        fireEvent.keyDown(screen.getByRole("group"), { key: "Escape" });
        expect(harness.decide).toHaveBeenCalledWith("ap-1", false);
    });

    it("keeps its question when another pane leaves it, and drops it when this one does", async () => {
        render(() => <BrowserCredentialApproval blockId="blk" />);
        await screen.findByRole("button", { name: "Deny" });
        const clear = harness.listeners.get("browser-pane-credential-approval-clear")!;
        clear({ approval_id: "ap-1", block_id: "another" });
        expect(screen.queryByRole("button", { name: "Deny" })).toBeTruthy();
        clear({ approval_id: "ap-1", block_id: "blk" });
        expect(screen.queryByRole("button", { name: "Deny" })).toBeNull();
    });
});
