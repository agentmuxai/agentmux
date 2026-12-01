// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Share dialog's own run: the buttons wait while the share is made, a refusal is shown and the dialog stays
 *  open, and the refusal stays on screen while the person tries again. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";

const loadShares = vi.fn<(id: string) => Promise<unknown>>();
const shareLogin = vi.fn<(id: string, agent: string) => Promise<unknown>>();
vi.mock("./vault-store", () => ({
    loadShares: (id: string) => loadShares(id),
    shareLogin: (id: string, agent: string) => shareLogin(id, agent),
    unshareLogin: vi.fn(),
}));

import { VaultShareDialog } from "./vault-share";

const entry = {
    id: "login-x",
    kind: "login",
    section: "logins",
    label: "Intranet",
    vault_id: "personal",
    fields: { site: "https://intranet.example" },
    tags: [],
    parts_set: [],
    grants: [],
    tail: "",
    versions: 0,
    created_at: 1,
    updated_at: 1,
    last_used_at: 0,
} as VaultEntryInfo;

beforeEach(() => {
    loadShares.mockReset().mockResolvedValue({ shares: [], agents: [{ uid: "u-1", name: "Builder" }] });
    shareLogin.mockReset().mockResolvedValue({ changed: true });
});
afterEach(cleanup);

const share = () => screen.getByRole("button", { name: "Share" }) as HTMLButtonElement;
const cancel = () => screen.getByRole("button", { name: "Cancel" }) as HTMLButtonElement;

async function choose(agent: string) {
    const select = screen.getByRole("combobox", { name: "Share with" }) as HTMLSelectElement;
    await waitFor(() => expect(Array.from(select.options).map((o) => o.value)).toContain(agent));
    fireEvent.change(select, { target: { value: agent } });
}

describe("the Share dialog", () => {
    it("shares with the chosen agent and closes", async () => {
        const onClose = vi.fn();
        render(() => <VaultShareDialog entry={entry} onClose={onClose} />);
        expect(share().disabled).toBe(true);
        await choose("u-1");
        fireEvent.click(share());
        await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
        expect(shareLogin).toHaveBeenCalledWith("login-x", "u-1");
        expect(screen.queryByRole("alert")).toBeNull();
    });

    it("says why a share was refused, stays open, and keeps the reason on screen while it tries again", async () => {
        shareLogin.mockRejectedValueOnce(new Error("that agent is gone"));
        const onClose = vi.fn();
        render(() => <VaultShareDialog entry={entry} onClose={onClose} />);
        await choose("u-1");
        fireEvent.click(share());
        await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("that agent is gone"));
        expect(onClose).not.toHaveBeenCalled();
        expect(cancel().disabled).toBe(false);
        expect(share().disabled).toBe(false);

        let answer!: (v: unknown) => void;
        shareLogin.mockReturnValueOnce(new Promise((r) => (answer = r)));
        fireEvent.click(share());
        await waitFor(() => expect(cancel().disabled).toBe(true));
        expect(share().getAttribute("aria-busy")).toBe("true");
        expect(screen.getByRole("alert").textContent).toBe("that agent is gone");
        answer({ changed: true });
        await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    });
});
