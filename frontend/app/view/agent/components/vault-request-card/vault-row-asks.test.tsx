// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Deny on a parked agent's row in My Agents. Silence is a yes here: srv lets the use go ahead when its countdown ends,
 *  so a Deny that did not arrive has to say so while there is time to press it again. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import type { UseRequest } from "@/types/rpc/UseRequest";

const h = vi.hoisted(() => ({ denied: 0, refusal: "" }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/view/vault/open-vault", () => ({ openVault: vi.fn(async () => {}), openVaultAt: vi.fn(async () => {}) }));

const now = Date.now();
const use = {
    id: "use-1", agent: "Builder", block_id: "", pane: "", entry_id: "api-key-github", entry_label: "GitHub token", what: "value", origin: "",
    page: "", field: "GH_TOKEN (value)", offer_always: true, agent_grant: false, reason: "", agent_reason: "", needs_value: false, kind: "api-key",
    command: "gh release create v1", cwd: "", replaces: false, signin: false, share: false, account: false, change: false, requested_ms: now,
    deadline_ms: now + 30_000, expires_ms: now + 120_000, goes_ahead: true, set_by: "", set_ms: 0, set_what: "",
} as UseRequest;
const vault = async (op: string): Promise<unknown> => {
    if (op === "list") return { entries: [], problem: null, requests: [], uses: [use], accounts: {}, backend: "keychain" };
    if (op === "answer_use") {
        h.denied++;
        // A server that hangs: the call never ends.
        if (!h.refusal) return new Promise(() => {});
        throw new Error(h.refusal);
    }
    return {};
};
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vault } }) }));

import { refreshVault } from "@/app/view/vault/vault-store";
import { VaultRowAsks } from "./vault-row-asks";

beforeEach(() => {
    h.denied = 0;
});
afterEach(cleanup);

const deny = async (refusal: string) => {
    h.refusal = refusal;
    await refreshVault();
    render(() => <VaultRowAsks agent="Builder" />);
    fireEvent.click(screen.getByRole("button", { name: "Deny" }));
    await waitFor(() => expect(h.denied).toBe(1));
    await new Promise((r) => setTimeout(r, 0));
};

it("a Deny that did not arrive says so while the countdown runs", async () => {
    await deny("the Vault did not answer");
    expect(screen.getByRole("alert").textContent).toContain("Press it again. (the Vault did not answer)");
});

it("a use already answered elsewhere is not a lost Deny", async () => {
    await deny("that request is no longer waiting");
    expect(screen.queryByRole("alert")).toBeNull();
});

it("a Deny with no answer says the use may still go ahead, and can be pressed again", async () => {
    h.refusal = "";
    await refreshVault();
    render(() => <VaultRowAsks agent="Builder" />);
    vi.useFakeTimers();
    try {
        fireEvent.click(screen.getByRole("button", { name: "Deny" }));
        expect(screen.queryByRole("alert")).toBeNull();
        await vi.advanceTimersByTimeAsync(5_000);
        expect(screen.getByRole("alert").textContent).toBe("No answer to Deny yet, so it may still go ahead. Press it again.");
        fireEvent.click(screen.getByRole("button", { name: "Deny" }));
        await vi.advanceTimersByTimeAsync(0);
        expect(h.denied).toBe(2);
    } finally {
        vi.useRealTimers();
    }
});
