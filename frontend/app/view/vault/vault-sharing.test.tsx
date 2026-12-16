// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Sharing a Vault with the person's other machines: the switch, the line for a Vault that arrived, the card that says agents here
 *  cannot use it yet, and the question each of them asks first
 *  (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.2 to 2.4). */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultInfo } from "@/types/rpc/VaultInfo";

const [vaults, setVaults] = createSignal<VaultInfo[]>([]);
const shareLan = vi.fn<(id: string) => Promise<unknown>>();
const stopSync = vi.fn<(id: string) => Promise<unknown>>();
const removeMachine = vi.fn<(id: string, machine: string) => Promise<unknown>>();
const [sharingSetting, setSharingSetting] = createSignal<boolean | undefined>(true);
vi.mock("@/app/store/global", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/global")>()),
    getSettingsKeyAtom: (key: string) => () => (key === "network:vault_sync" ? sharingSetting() : undefined),
}));
const updateVault = vi.fn<(id: string, name: string, agents: unknown) => Promise<unknown>>();
const allowJoin = vi.fn<(id: string, machine: string) => Promise<unknown>>();
vi.mock("./vault-store", () => ({
    vaultList: () => vaults(),
    shareLan: (id: string) => shareLan(id),
    stopSync: (id: string) => stopSync(id),
    allowJoin: (id: string, machine: string) => allowJoin(id, machine),
    removeMachine: (id: string, machine: string) => removeMachine(id, machine),
    updateVault: (id: string, name: string, agents: unknown) => updateVault(id, name, agents),
}));

import { VaultArrivalCards, VaultJoinCards, VaultSharingSection, arrivedName } from "./vault-sharing";

const here: VaultInfo = { id: "vault-w", name: "Work", agents: { mode: "all" }, entries: 2, label: "Work", sharing: null };
const shared: VaultInfo = { ...here, sharing: { tier: "lan", role: "origin", from: "", joins: [], machines: [], removed: false } };
const arrived: VaultInfo = {
    id: "vault-r",
    name: "Work (from maple-laptop)",
    agents: { mode: "none" },
    entries: 2,
    label: "Work (from maple-laptop)",
    sharing: { tier: "lan", role: "replica", from: "maple-laptop", joins: [], machines: [], removed: false },
};beforeEach(() => {
    for (const f of [shareLan, stopSync, updateVault, allowJoin, removeMachine]) f.mockReset().mockResolvedValue({});
    setVaults([]);
    setSharingSetting(true);
});
afterEach(cleanup);

describe("a Vault's name where it came from", () => {
    it("is the name it had there", () => {
        expect(arrivedName("Work (from maple-laptop)")).toBe("Work");
        expect(arrivedName("Work")).toBe("Work");
    });
});

describe("the switch while Vault sharing is off in the settings", () => {
    it("is not shown for a Vault that is not shared, whether the setting is off or absent", () => {
        setVaults([here]);
        for (const off of [false, undefined]) {
            setSharingSetting(off);
            const { unmount } = render(() => <VaultSharingSection vaultId="vault-w" />);
            expect(screen.queryByRole("switch")).toBeNull();
            unmount();
        }
    });

    it("is still shown for a Vault that is already shared, so it can be stopped", () => {
        setVaults([shared, arrived]);
        setSharingSetting(undefined);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(screen.getByRole("switch").getAttribute("aria-checked")).toBe("true");
        cleanup();
        render(() => <VaultSharingSection vaultId="vault-r" />);
        expect(screen.getByRole("button", { name: "Stop syncing on this computer" })).toBeTruthy();
    });
});

describe("the switch in a Vault's form", () => {
    it("asks first, says what is shown, and turns sharing on only when the person confirms", async () => {
        setVaults([here]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        const toggle = screen.getByRole("switch", { name: "Share with my other machines on this network" });
        expect(toggle.getAttribute("aria-checked")).toBe("false");
        fireEvent.click(toggle);
        expect(screen.getByText("Share Work with your other machines?")).toBeTruthy();
        expect(screen.getByText(/Every value in Work is shown to your other machines/)).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(shareLan).not.toHaveBeenCalled();
        fireEvent.click(toggle);
        fireEvent.click(screen.getByRole("button", { name: "Share" }));
        await waitFor(() => expect(shareLan).toHaveBeenCalledWith("vault-w"));
    });

    it("is on for a Vault that is shared, and turning it off says the Vault stays and the others still list this machine", async () => {
        setVaults([shared]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        const toggle = screen.getByRole("switch", { name: "Share with my other machines on this network" });
        expect(toggle.getAttribute("aria-checked")).toBe("true");
        fireEvent.click(toggle);
        expect(screen.getByText("Stop sharing Work?")).toBeTruthy();
        expect(screen.getByText(/still list this one until you remove it there; removing it there is what cuts it off/)).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Stop sharing" }));
        await waitFor(() => expect(stopSync).toHaveBeenCalledWith("vault-w"));
    });

    it("says where a Vault that arrived came from, and stops syncing it only after the question", async () => {
        setVaults([arrived]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        expect(screen.getByText("Shared from maple-laptop.")).toBeTruthy();
        expect(screen.queryByRole("switch")).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Stop syncing on this computer" }));
        expect(screen.getByText("Stop syncing Work (from maple-laptop) on this computer?")).toBeTruthy();
        expect(screen.getByText(/deletes its copy of Work \(from maple-laptop\) and its keys/)).toBeTruthy();
        expect(stopSync).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Stop syncing" }));
        await waitFor(() => expect(stopSync).toHaveBeenCalledWith("vault-r"));
    });

    it("shows the reason when the host refuses", async () => {
        shareLan.mockRejectedValue(new Error("another AgentMux on this computer is the one that syncs"));
        setVaults([here]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        fireEvent.click(screen.getByRole("switch", { name: "Share with my other machines on this network" }));
        fireEvent.click(screen.getByRole("button", { name: "Share" }));
        await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("another AgentMux on this computer is the one that syncs"));
    });
});

describe("the card for a Vault that arrived", () => {
    it("says agents here cannot use it, and Allow agents lets them", async () => {
        setVaults([here, arrived]);
        render(() => <VaultArrivalCards />);
        expect(screen.getByText("Work arrived from maple-laptop")).toBeTruthy();
        expect(screen.getByText("Agents on this computer cannot use it until you allow them.")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Allow agents" }));
        await waitFor(() => expect(updateVault).toHaveBeenCalledWith("vault-r", "Work (from maple-laptop)", { mode: "all" }));
    });

    it("is not shown once agents are allowed, nor for a Vault made here", () => {
        setVaults([shared, { ...arrived, agents: { mode: "all" } }]);
        render(() => <VaultArrivalCards />);
        expect(screen.queryByText(/arrived from/)).toBeNull();
    });
});

describe("a machine that asks to join a shared Vault", () => {
    const asked: VaultInfo = { ...shared, sharing: { tier: "lan", role: "origin", from: "", joins: [{ machine: "3fa91c27d0aa", name: "studio-pc" }], machines: [], removed: false } };

    it("is shown under the Vaults row with what it is and what it would be shown, and is allowed only by the person's yes", async () => {
        setVaults([asked]);
        render(() => <VaultJoinCards />);
        expect(screen.getByText("studio-pc (3fa91c27) asks to join Work")).toBeTruthy();
        expect(screen.getByText(/It is a machine of yours/)).toBeTruthy();
        expect(allowJoin).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Allow" }));
        await waitFor(() => expect(allowJoin).toHaveBeenCalledWith("vault-w", "3fa91c27d0aa"));
    });

    it("is hidden by Not now without being allowed, and shows a refusal the host gives", async () => {
        setVaults([asked]);
        render(() => <VaultJoinCards />);
        fireEvent.click(screen.getByRole("button", { name: "Not now" }));
        expect(screen.queryByText(/asks to join/)).toBeNull();
        expect(allowJoin).not.toHaveBeenCalled();
        cleanup();
        allowJoin.mockRejectedValue(new Error("that machine is no longer asking to join"));
        render(() => <VaultJoinCards />);
        fireEvent.click(screen.getByRole("button", { name: "Allow" }));
        await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("no longer asking"));
    });

    it("has no card when nothing waits", () => {
        setVaults([shared, arrived]);
        render(() => <VaultJoinCards />);
        expect(screen.queryByText(/asks to join/)).toBeNull();
    });
});

describe("the machines in a shared Vault", () => {
    const two: VaultInfo = {
        ...shared,
        sharing: {
            tier: "lan",
            role: "origin",
            from: "",
            joins: [],
            removed: false,
            machines: [
                { id: "aaaa1111bbbb", name: "maple-laptop", here: true },
                { id: "3fa91c27d0aa", name: "studio-pc", here: false },
            ],
        },
    };

    it("lists them, says which is here, and offers Remove only for another machine", () => {
        setVaults([two]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(screen.getByText("maple-laptop (aaaa1111), this computer")).toBeTruthy();
        expect(screen.getByText("studio-pc (3fa91c27)")).toBeTruthy();
        expect(screen.getAllByRole("button", { name: "Remove" })).toHaveLength(1);
    });

    it("asks first, says what the machine keeps, and removes it only when the person confirms, then lists what it could read", async () => {
        removeMachine.mockResolvedValue({ machine: "studio-pc", epoch: 1, held: [{ id: "e1", label: "Invoice provider key" }, { id: "e2", label: "Mail login" }] });
        setVaults([two]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        fireEvent.click(screen.getByRole("button", { name: "Remove" }));
        expect(screen.getByText("Remove studio-pc (3fa91c27) from Work?")).toBeTruthy();
        expect(screen.getByText(/new key that studio-pc \(3fa91c27\) is never given/)).toBeTruthy();
        expect(screen.getByText(/It keeps what it already has/)).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(removeMachine).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Remove" }));
        const buttons = screen.getAllByRole("button", { name: "Remove" });
        fireEvent.click(buttons[buttons.length - 1]);
        await waitFor(() => expect(removeMachine).toHaveBeenCalledWith("vault-w", "3fa91c27d0aa"));
        await waitFor(() => expect(screen.getByText("studio-pc (3fa91c27) was removed from Work")).toBeTruthy());
        expect(screen.getByText(/It keeps the 2 entries it could read here/)).toBeTruthy();
        expect(screen.getByText("Invoice provider key")).toBeTruthy();
        expect(screen.getByText("Mail login")).toBeTruthy();
    });

    it("shows the reason when the host refuses a removal", async () => {
        removeMachine.mockRejectedValue(new Error("this machine is catching up with the others: try again in a minute"));
        setVaults([two]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        fireEvent.click(screen.getByRole("button", { name: "Remove" }));
        const buttons = screen.getAllByRole("button", { name: "Remove" });
        fireEvent.click(buttons[buttons.length - 1]);
        await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("catching up"));
    });

    it("lists nothing when no other machine is in the Vault, and tells a machine that was removed so", () => {
        setVaults([shared]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(screen.queryByText("Machines in Work")).toBeNull();
        cleanup();
        setVaults([{ ...arrived, sharing: { tier: "lan", role: "replica", from: "maple-laptop", joins: [], machines: [], removed: true } }]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        expect(screen.getByText(/This computer was removed from Work\. It keeps what it had and receives nothing new/)).toBeTruthy();
    });

    it("says in the question to stop that stopping does not cut this computer off", () => {
        setVaults([shared]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        fireEvent.click(screen.getByRole("switch", { name: "Share with my other machines on this network" }));
        expect(screen.getByText(/does not remove this computer from Work on your other computers, and does not change its key/)).toBeTruthy();
    });
});
