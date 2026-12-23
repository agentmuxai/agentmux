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
const askRejoin = vi.fn<(id: string) => Promise<unknown>>();
const keepMachine = vi.fn<(id: string, machine: string) => Promise<unknown>>();
const [sharingSetting, setSharingSetting] = createSignal<boolean | undefined>(true);
vi.mock("@/app/store/global", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/global")>()),
    getSettingsKeyAtom: (key: string) => () => (key === "network:vault_sync" ? sharingSetting() : undefined),
}));
const updateVault = vi.fn<(id: string, name: string, agents: unknown) => Promise<unknown>>();
const allowJoin = vi.fn<(id: string, machine: string) => Promise<unknown>>();
const stopPreview = vi.fn<(id: string) => Promise<{ entries: number; stay: number }>>();
vi.mock("./vault-store", () => ({
    vaultList: () => vaults(),
    shareLan: (id: string) => shareLan(id),
    stopSync: (id: string) => stopSync(id),
    stopPreview: (id: string) => stopPreview(id),
    allowJoin: (id: string, machine: string) => allowJoin(id, machine),
    removeMachine: (id: string, machine: string) => removeMachine(id, machine),
    askRejoin: (id: string) => askRejoin(id),
    keepMachine: (id: string, machine: string) => keepMachine(id, machine),
    updateVault: (id: string, name: string, agents: unknown) => updateVault(id, name, agents),
}));

import { VaultArrivalCards, VaultJoinCards, VaultSharingSection, arrivedName } from "./vault-sharing";

const here: VaultInfo = { id: "vault-w", name: "Work", agents: { mode: "all" }, entries: 2, label: "Work", sharing: null };
const shared: VaultInfo = { ...here, sharing: { tier: "lan", role: "origin", from: "", joins: [], machines: [], removed: false, rejoining: false } };
const arrived: VaultInfo = {
    id: "vault-r",
    name: "Work (from maple-laptop)",
    agents: { mode: "none" },
    entries: 2,
    label: "Work (from maple-laptop)",
    sharing: { tier: "lan", role: "replica", from: "maple-laptop", joins: [], machines: [], removed: false, rejoining: false },
};beforeEach(() => {
    for (const f of [shareLan, stopSync, updateVault, allowJoin, removeMachine, askRejoin, keepMachine]) f.mockReset().mockResolvedValue({});
    stopPreview.mockReset().mockResolvedValue({ entries: 2, stay: 0 });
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

    it("says, before stopping, that entries no other computer has stay in the Vault being stopped", () => {
        setVaults([arrived]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        fireEvent.click(screen.getByRole("button", { name: "Stop syncing on this computer" }));
        expect(screen.getByText(/are not deleted: they stay in Work \(from maple-laptop\), which then stays on this computer/)).toBeTruthy();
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
    const asked: VaultInfo = { ...shared, sharing: { tier: "lan", role: "origin", from: "", joins: [{ machine: "3fa91c27d0aa", name: "studio-pc", left_out: false }], machines: [], removed: false, rejoining: false } };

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

    it("offers Don't allow only for one let in by a change that didn't go through, asks in the card, and says what it could read", async () => {
        setVaults([asked]);
        render(() => <VaultJoinCards />);
        expect(screen.queryByRole("button", { name: "Don't allow" })).toBeNull();
        cleanup();
        removeMachine.mockResolvedValue({ machine: "studio-pc", epoch: 2, held: [{ id: "e1", label: "Invoice provider key" }] });
        setVaults([{ ...asked, sharing: { ...asked.sharing!, joins: [{ machine: "3fa91c27d0aa", name: "studio-pc", left_out: true }] } }]);
        render(() => <VaultJoinCards />);
        fireEvent.click(screen.getByRole("button", { name: "Don't allow" }));
        expect(screen.getByText("Keep studio-pc (3fa91c27) out of Work?")).toBeTruthy();
        expect(removeMachine).not.toHaveBeenCalled();
        const yes = screen.getAllByRole("button", { name: "Don't allow" }).at(-1)!;
        fireEvent.click(yes);
        await waitFor(() => expect(removeMachine).toHaveBeenCalledWith("vault-w", "3fa91c27d0aa"));
        await waitFor(() => expect(screen.getByText("studio-pc (3fa91c27) was removed from Work")).toBeTruthy());
        expect(screen.getByText("Invoice provider key")).toBeTruthy();
        expect(allowJoin).not.toHaveBeenCalled();
    });

    it("has no card when nothing waits", () => {
        setVaults([shared, arrived]);
        render(() => <VaultJoinCards />);
        expect(screen.queryByText(/asks to join/)).toBeNull();
    });
});

describe("the cards that give a Vault or agents something", () => {
    // What a person alone may answer is marked for them: an agent's look and clicks leave it out.
    const persons = (name: string) => screen.getByRole("button", { name }).closest("[data-operator-only][data-operator-item]");

    it("marks the card for a Vault that arrived as the person's own", () => {
        setVaults([arrived]);
        render(() => <VaultArrivalCards />);
        expect(persons("Allow agents")).not.toBeNull();
        expect(persons("Stop syncing on this computer")).not.toBeNull();
    });

    it("marks the card for a machine that asks to join as the person's own", () => {
        setVaults([{ ...shared, sharing: { ...shared.sharing!, joins: [{ machine: "0123456789abcdef", name: "maple-laptop", left_out: true }] } }]);
        render(() => <VaultJoinCards />);
        expect(persons("Allow")).not.toBeNull();
        expect(persons("Don't allow")).not.toBeNull();
    });
});

describe("the question before stopping on a computer that has a copy", () => {
    it("says how many entries would stay as things stand, and that one not heard from keeps them", async () => {
        stopPreview.mockResolvedValue({ entries: 5, stay: 3 });
        setVaults([arrived]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        fireEvent.click(screen.getByRole("button", { name: "Stop syncing on this computer" }));
        await waitFor(() => expect(document.body.textContent).toContain("As things stand, 3 of its 5 entries would stay here."));
        expect(document.body.textContent).toContain("in the last 15 minutes");
        expect(stopPreview).toHaveBeenCalledWith("vault-r");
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
            rejoining: false,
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

    it("counts one entry it could read as one", async () => {
        removeMachine.mockResolvedValue({ machine: "studio-pc", epoch: 1, held: [{ id: "e1", label: "Mail login" }] });
        setVaults([two]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        fireEvent.click(screen.getByRole("button", { name: "Remove" }));
        const buttons = screen.getAllByRole("button", { name: "Remove" });
        fireEvent.click(buttons[buttons.length - 1]);
        await waitFor(() => expect(screen.getByText(/It keeps the 1 entry it could read here/)).toBeTruthy());
    });

    const stuck = { state: "unshared", behind: 1, at: 0, machine: "studio-pc", stuck_id: "3fa91c27d0aa", stuck_name: "studio-pc" };

    it("offers to remove or keep a machine nobody can remove again, and keeps it only when the person confirms", async () => {
        setVaults([{ ...two, sharing: { ...two.sharing!, sync: stuck } }]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(screen.getByText(/removing studio-pc \(3fa91c27\) didn't go through, and the computer that asked is no longer in Work/)).toBeTruthy();
        expect(screen.getByRole("button", { name: "Remove studio-pc (3fa91c27)" })).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Keep studio-pc (3fa91c27)" }));
        expect(screen.getByText("Keep studio-pc (3fa91c27) in Work?")).toBeTruthy();
        expect(keepMachine).not.toHaveBeenCalled();
        fireEvent.click(screen.getByRole("button", { name: "Keep and share" }));
        await waitFor(() => expect(keepMachine).toHaveBeenCalledWith("vault-w", "3fa91c27d0aa"));
        expect(removeMachine).not.toHaveBeenCalled();
    });

    it("says a change waits for a new key, with nothing for the person to press", () => {
        setVaults([{ ...two, sharing: { ...two.sharing!, sync: { state: "new_key", behind: 1, at: 0, machine: "studio-pc" } } }]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(screen.getByText(/1 change made here waits for a new key, because removing studio-pc didn't go through/)).toBeTruthy();
        expect(screen.queryByRole("button", { name: /Keep/ })).toBeNull();
    });

    it("says the list of machine changes is full and what to do, with nothing to press", () => {
        setVaults([{ ...two, sharing: { ...two.sharing!, sync: { state: "full", behind: 1, at: 0, machine: "studio-pc" } } }]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(screen.getByText(/list of machine changes is full, so studio-pc can't be taken out again/)).toBeTruthy();
        expect(screen.queryByRole("button", { name: /Keep/ })).toBeNull();
    });

    it("offers only to remove a machine that is no longer listed", () => {
        setVaults([{ ...two, sharing: { ...two.sharing!, sync: { ...stuck, stuck_gone: true } } }]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(screen.getByText(/Changes made here wait until you remove it/)).toBeTruthy();
        expect(screen.getByRole("button", { name: "Remove studio-pc (3fa91c27)" })).toBeTruthy();
        expect(screen.queryByRole("button", { name: /Keep/ })).toBeNull();
    });

    it("removes that machine from the same line", async () => {
        removeMachine.mockResolvedValue({ machine: "studio-pc", epoch: 2, held: [] });
        setVaults([{ ...two, sharing: { ...two.sharing!, sync: stuck } }]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        fireEvent.click(screen.getByRole("button", { name: "Remove studio-pc (3fa91c27)" }));
        const panel = screen.getByText("Remove studio-pc (3fa91c27) from Work?").closest(".ui-confirm-panel");
        fireEvent.click(panel!.querySelector(".ui-tone-danger")!);
        await waitFor(() => expect(removeMachine).toHaveBeenCalledWith("vault-w", "3fa91c27d0aa"));
        expect(keepMachine).not.toHaveBeenCalled();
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
        setVaults([{ ...arrived, sharing: { tier: "lan", role: "replica", from: "maple-laptop", joins: [], machines: [], removed: true, rejoining: false } }]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        expect(screen.getByText(/This computer was removed from Work\. It keeps what it had and receives nothing new/)).toBeTruthy();
    });

    it("lets a machine that was removed ask to join again, and says it asked while it waits for a person on another machine", async () => {
        const removed: VaultInfo = { ...arrived, sharing: { ...arrived.sharing!, removed: true } };
        setVaults([removed]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        fireEvent.click(screen.getByRole("button", { name: "Ask to join again" }));
        await waitFor(() => expect(askRejoin).toHaveBeenCalledWith("vault-r"));
        cleanup();
        setVaults([{ ...removed, sharing: { ...removed.sharing!, rejoining: true } }]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        expect(screen.queryByRole("button", { name: "Ask to join again" })).toBeNull();
        expect(screen.getByText(/Asked to join Work again. Someone has to allow it on one of your other computers that is in it/)).toBeTruthy();
        expect(screen.queryByRole("alert")).toBeNull();
        cleanup();
        const sync = { state: "rejoin_short", behind: 0, at: 0, stuck_gone: false };
        setVaults([{ ...removed, sharing: { ...removed.sharing!, rejoining: true, sync } }]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        expect(screen.getByRole("alert").textContent).toMatch(/list of computers is missing changes this one has, so nothing was taken/);
    });

    it("offers no ask to join again to a machine that is in the Vault", () => {
        setVaults([arrived]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        expect(screen.queryByRole("button", { name: "Ask to join again" })).toBeNull();
    });

    it("says in the question to stop that stopping does not cut this computer off", () => {
        setVaults([shared]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        fireEvent.click(screen.getByRole("switch", { name: "Share with my other machines on this network" }));
        expect(screen.getByText(/does not remove this computer from Work on your other computers, and does not change its key/)).toBeTruthy();
    });
});

describe("stopping a Vault that is also in AgentMux Cloud", () => {
    const cloud = (v: VaultInfo): VaultInfo => ({ ...v, sharing: { ...v.sharing!, cloud: true } });

    it("says for a Vault made here that nothing is deleted and that it stays in the cloud", async () => {
        setVaults([cloud(shared)]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        fireEvent.click(screen.getByRole("switch", { name: "Share with my other machines on this network" }));
        expect(screen.getByText("Stop syncing Work over your network?")).toBeTruthy();
        expect(screen.getByText(/stay on this computer and in AgentMux Cloud.*Nothing is deleted/)).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Stop syncing" }));
        await waitFor(() => expect(stopSync).toHaveBeenCalledWith("vault-w"));
    });

    it("does not say for a Vault that arrived that its copy is deleted", () => {
        setVaults([cloud(arrived)]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        fireEvent.click(screen.getByRole("button", { name: "Stop syncing over your network" }));
        expect(screen.getByText("Stop syncing Work (from maple-laptop) over your network?")).toBeTruthy();
        expect(screen.queryByText(/deletes its copy/)).toBeNull();
    });
});

describe("how this computer stands with the others", () => {
    const withSharing = (extra: Partial<NonNullable<VaultInfo["sharing"]>>): VaultInfo => ({
        ...shared,
        sharing: { tier: "lan", role: "origin", from: "", joins: [], machines: [], removed: false, rejoining: false, ...extra },
    });

    it("says in sync with when it was checked, how many changes are still to come, or that the others could not be reached", () => {
        const at = Date.now() - 5 * 60_000;
        for (const [sync, text] of [
            [{ state: "in_sync", behind: 0, at }, /In sync, checked 5 min ago/],
            [{ state: "behind", behind: 1, at }, /^1 change from your other computers is still to come$/],
            [{ state: "behind", behind: 12, at }, /^12 changes from your other computers are still to come$/],
            [{ state: "unsent", behind: 1, at }, /^Not in sync: 1 change made here hasn't reached all your other computers yet$/],
            [{ state: "unsent", behind: 3, at }, /^Not in sync: 3 changes made here haven't reached all your other computers yet$/],
            [{ state: "unreachable", behind: 0, at }, /Your other computers could not be reached, last tried 5 min ago/],
            [{ state: "no_agent", behind: 0, at }, /This computer cannot share yet: it has no agent to sign its requests with/],
            [{ state: "no_key", behind: 0, at }, /This computer cannot share yet: its Vault key could not be read/],
            [{ state: "clock", behind: 0, at }, /^Not in sync: some changes are dated in the future\. Check the date and time on your computers\.$/],
            [{ state: "refused", behind: 0, at }, /^Not in sync: some changes were refused, and are tried again$/],
            [{ state: "unreadable", behind: 1, at }, /^Not in sync: 1 entry on this computer can't be read, so it isn't shared$/],
            [{ state: "unreadable", behind: 2, at }, /^Not in sync: 2 entries on this computer can't be read, so they aren't shared$/],
            [{ state: "stalled", behind: 0, at }, /^Not in sync: syncing didn't finish on this computer\. It tries again\.$/],
            [{ state: "waiting", behind: 1, at }, /^1 change could not be applied here yet$/],
            [{ state: "waiting", behind: 3, at }, /^3 changes could not be applied here yet$/],
            [{ state: "peer_review", behind: 0, at, machine: "maple-laptop" }, /^Not in sync: maple-laptop holds entries back until something is settled there\.$/],
            [{ state: "peer_review", behind: 0, at }, /^Not in sync: A machine holds entries back/],
            [{ state: "not_listed", behind: 0, at, machine: "maple-laptop" }, /^Not in sync: maple-laptop doesn't share this Vault with this computer now\.$/],
            [{ state: "unshared", behind: 2, at, machine: "maple-laptop" }, /^Not in sync: 2 changes made here wait, because removing maple-laptop didn't go through\./],
        ] as const) {
            setVaults([withSharing({ sync })]);
            const { unmount } = render(() => <VaultSharingSection vaultId="vault-w" />);
            expect(document.querySelector(".vault-sync-line")?.textContent).toMatch(text);
            unmount();
        }
        setVaults([withSharing({})]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(document.querySelector(".vault-sync-line")).toBeNull();
    });

    it("goes on counting how long ago it was checked", () => {
        vi.useFakeTimers();
        try {
            setVaults([withSharing({ sync: { state: "in_sync", behind: 0, at: Date.now() - 2 * 60_000 } as never })]);
            render(() => <VaultSharingSection vaultId="vault-w" />);
            expect(document.querySelector(".vault-sync-line")?.textContent).toContain("2 min ago");
            vi.advanceTimersByTime(14 * 60_000);
            expect(document.querySelector(".vault-sync-line")?.textContent).toContain("16 min ago");
        } finally {
            vi.useRealTimers();
        }
    });

    it("says how many of its own earlier changes it is missing and who shows them, with the way out, and says nothing when it is not held", () => {
        setVaults([withSharing({ held: { missing: 3, by: "studio-pc" } })]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        const notice = screen.getByText(/Work is waiting for this computer's own earlier changes/).closest(".vault-arrival-card")!;
        expect(notice.textContent).toContain("missing 3 of its own earlier changes to Work");
        expect(notice.textContent).toContain("saved here and not shared");
        expect(notice.textContent).toContain("studio-pc shows it holds them.");
        expect(notice.textContent).toContain("remove this computer from Work on another of your computers");
        cleanup();
        setVaults([withSharing({ held: { missing: 1, by: "" } })]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        const one = document.querySelector(".vault-arrival-card")!;
        expect(one.textContent).toContain("missing 1 of its own earlier changes");
        expect(one.textContent).not.toContain("shows it holds");
        cleanup();
        setVaults([withSharing({})]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(document.querySelector(".vault-arrival-card")).toBeNull();
    });

    it("says how many of its own earlier changes a restore took back and from which machine, and nothing when there was none", () => {
        setVaults([withSharing({ restored: { count: 4, by: "studio-pc" } })]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        const line = document.querySelector('[data-state="restored"]')!;
        expect(line.textContent).toBe("This computer looked restored from a backup of Work and took back 4 of its own earlier changes from studio-pc.");
        cleanup();
        setVaults([withSharing({ restored: { count: 1, by: "" } })]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(document.querySelector('[data-state="restored"]')!.textContent).toBe("This computer looked restored from a backup of Work and took back 1 of its own earlier changes.");
        cleanup();
        setVaults([withSharing({})]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(document.querySelector('[data-state="restored"]')).toBeNull();
    });

    it("names each machine whose records were refused and how many, and says nothing when none were", () => {
        setVaults([withSharing({ forks: [{ machine: "studio-pc", count: 1 }, { machine: "desk", count: 4 }] })]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        const lines = [...document.querySelectorAll('.vault-sync-line[data-state="refused"]')].map((n) => n.textContent);
        expect(lines[0]).toContain("1 record from studio-pc was refused");
        expect(lines[1]).toContain("4 records from desk were refused");
        cleanup();
        setVaults([withSharing({})]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(document.querySelector('[data-state="refused"]')).toBeNull();
    });

    it("lists the machines that joined and were removed, the latest last", () => {
        setVaults([
            withSharing({
                history: [
                    { kind: "joined", machine: "studio-pc", by: "", at: Date.now() - 2 * 3_600_000 },
                    { kind: "removed", machine: "old-tablet", by: "maple-laptop", at: 0 },
                ],
            }),
        ]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        const lines = Array.from(document.querySelectorAll(".vault-machine-history li")).map((li) => li.textContent);
        expect(lines).toEqual(["studio-pc joined, 2 h ago", "old-tablet was removed by maple-laptop"]);
        expect(screen.getByText("History of the machines in Work")).toBeTruthy();
    });

    it("says nothing about the others on a computer that was removed", () => {
        setVaults([{ ...arrived, sharing: { ...arrived.sharing!, removed: true, sync: { state: "in_sync", behind: 0, at: Date.now() } } }]);
        render(() => <VaultSharingSection vaultId="vault-r" />);
        expect(document.querySelector(".vault-sync-line")).toBeNull();
    });
});

describe("the history of changes refused for their date", () => {
    it("names the computer whose clock to check", () => {
        const history = [
            { kind: "clock", machine: "maple-laptop", by: "", at: Date.now() - 5 * 60_000 },
            { kind: "clockHere", machine: "", by: "", at: Date.now() - 5 * 60_000 },
        ];
        setVaults([{ ...shared, sharing: { tier: "lan", role: "origin", from: "", joins: [], machines: [], removed: false, rejoining: false, history } }]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        const lines = Array.from(document.querySelectorAll(".vault-machine-history li")).map((li) => li.textContent);
        expect(lines).toEqual([
            "A change from maple-laptop was refused, dated in the future, 5 min ago. Check its date and time.",
            "A change from this computer was refused, dated in the future, 5 min ago. Check its date and time.",
        ]);
    });
});

describe("a computer removed here that is let back in elsewhere", () => {
    it("is said with Remove beside it, and is a line of the history", () => {
        const let_back = [{ id: "3fa91c27d0aa", machine: "studio-pc", by: "maple-laptop" }];
        const history = [{ kind: "letBack", machine: "studio-pc", by: "maple-laptop", at: Date.now() - 5 * 60_000 }];
        setVaults([{ ...shared, sharing: { tier: "lan", role: "origin", from: "", joins: [], machines: [], removed: false, rejoining: false, let_back, history } }]);
        render(() => <VaultSharingSection vaultId="vault-w" />);
        expect(document.querySelector('[data-state="let_back"]')?.textContent).toBe("studio-pc (3fa91c27) was let back in on maple-laptop, after you removed it here.");
        expect(Array.from(document.querySelectorAll("button")).map((b) => b.textContent)).toContain("Remove studio-pc (3fa91c27)");
        expect(Array.from(document.querySelectorAll(".vault-machine-history li")).map((li) => li.textContent)).toEqual([
            "studio-pc was let back in on maple-laptop, after you removed it here, 5 min ago",
        ]);
    });
});
