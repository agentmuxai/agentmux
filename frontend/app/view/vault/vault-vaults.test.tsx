// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Several Vaults in the pane: the Vaults row (the dropdown, Change, Delete, New Vault), Move to and the sign-in
 *  Vault of each browser profile
 *  (docs/specs/SPEC_VAULT_SHARED_ACROSS_MACHINES_LAN_AND_CLOUD_2026_11_01.md §5). */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import type { VaultInfo } from "@/types/rpc/VaultInfo";

const vaults: VaultInfo[] = [
    { id: "personal", name: "Personal", agents: { mode: "all" }, entries: 3, label: "Personal", sharing: null },
    { id: "vault-w", name: "Work", agents: { mode: "named", agents: ["builder", "agent2-6"] }, entries: 1, label: "Work", sharing: null },
    { id: "vault-n", name: "Mine only", agents: { mode: "none" }, entries: 0, label: "Mine only", sharing: null },
];
const moveEntry = vi.fn<(id: string, vaultId: string) => Promise<unknown>>();
const createVault = vi.fn<(name: string, agents: unknown) => Promise<unknown>>();
const updateVault = vi.fn<(id: string, name: string, agents: unknown) => Promise<unknown>>();
const deleteVault = vi.fn<(id: string) => Promise<unknown>>();
const setSigninVault = vi.fn<(profile: string, vaultId: string) => Promise<unknown>>();
// The list as the pane has it, so a test can take a Vault away from under an open form.
const [listed, setListed] = createSignal<VaultInfo[]>(vaults);
vi.mock("./vault-store", () => ({
    vaultList: () => listed(),
    signinVaultOf: () => ({ "profile:p-1": "vault-w" }),
    moveEntry: (id: string, v: string) => moveEntry(id, v),
    createVault: (n: string, a: unknown) => createVault(n, a),
    updateVault: (i: string, n: string, a: unknown) => updateVault(i, n, a),
    deleteVault: (id: string) => deleteVault(id),
    setSigninVault: (p: string, v: string) => setSigninVault(p, v),
}));
vi.mock("@/app/view/browser/browser-profiles", () => ({
    ensureBrowserProfiles: () => {},
    browserProfiles: () => [
        { id: "p-1", name: "Work profile", color: "#112233", created_at: 1, agents_allowed: false },
        { id: "agent-x", name: "Agent X", color: "#445566", created_at: 1, agents_allowed: false, owner_agent: "x" },
    ],
}));

import { parseAgentIds } from "./vault-manage";
import { VaultPicker } from "./vault-picker";
import { VaultMoveDialog, agentsSummary } from "./vault-vaults";

const entry: VaultEntryInfo = {
    id: "api-key-openai",
    kind: "api-key",
    section: "api-keys",
    label: "OpenAI",
    vault_id: "personal",
    fields: {},
    tags: [],
    parts_set: ["value"],
    grants: [],
    tail: "9xQ2",
    versions: 0,
    created_at: 1,
    updated_at: 1,
    last_used_at: 0,
};

beforeEach(() => {
    setListed(vaults);
    for (const f of [moveEntry, createVault, updateVault, deleteVault, setSigninVault]) f.mockReset().mockResolvedValue({});
});
afterEach(cleanup);

describe("which agents a Vault is for", () => {
    it("says it in a few words", () => {
        expect(agentsSummary({ mode: "all" })).toBe("All agents");
        expect(agentsSummary({ mode: "none" })).toBe("No agents: only you");
        expect(agentsSummary({ mode: "named", agents: ["a", "b"] })).toBe("Only a, b");
        expect(agentsSummary({ mode: "named", agents: [] })).toBe("No agents: only you");
    });

    it("reads typed agent ids at commas and spaces", () => {
        expect(parseAgentIds(" agent2-6, builder ;qa\n")).toEqual(["agent2-6", "builder", "qa"]);
        expect(parseAgentIds("")).toEqual([]);
    });
});

describe("the Vaults row", () => {
    const row = () => document.querySelector(".vault-picker") as HTMLElement;

    it("offers every Vault with its count, and All, in one dropdown; nothing opens a dialog of Vaults", () => {
        const onChange = vi.fn();
        render(() => <VaultPicker value="" onChange={onChange} />);
        const select = screen.getByRole("combobox", { name: "Vault" }) as HTMLSelectElement;
        expect(Array.from(select.options).map((o) => o.textContent)).toEqual(["All Vaults", "Personal (3)", "Work (1)", "Mine only (0)"]);
        fireEvent.change(select, { target: { value: "vault-w" } });
        expect(onChange).toHaveBeenCalledWith("vault-w");
        expect(screen.queryByRole("button", { name: "Vaults" })).toBeNull();
        expect(screen.getByRole("button", { name: "New Vault" })).toBeTruthy();
    });

    it("says who the chosen Vault is for, with Change and Delete for it; Personal can't be deleted", () => {
        const [value, setValue] = createSignal("vault-w");
        render(() => <VaultPicker value={value()} onChange={setValue} />);
        expect(row().textContent).toContain("Only builder, agent2-6");
        expect(screen.getByRole("button", { name: "Change Work" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Delete Work" })).toBeTruthy();
        setValue("personal");
        expect(row().textContent).toContain("All agents");
        expect(screen.getByRole("button", { name: "Change Personal" })).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Delete Personal" })).toBeNull();
        // All Vaults: there is no one Vault to change.
        setValue("");
        expect(screen.queryByRole("button", { name: /^Change / })).toBeNull();
    });

    it("takes the only Vault there is as the chosen one, with no All to choose", () => {
        const others = vaults.splice(1);
        try {
            render(() => <VaultPicker value="" onChange={() => {}} />);
            const select = screen.getByRole("combobox", { name: "Vault" }) as HTMLSelectElement;
            expect(Array.from(select.options).map((o) => o.textContent)).toEqual(["Personal (3)"]);
            expect(row().textContent).toContain("All agents");
            expect(screen.getByRole("button", { name: "Change Personal" })).toBeTruthy();
        } finally {
            vaults.push(...others);
        }
    });

    it("adds a Vault for named agents in the pane, and shows the new Vault", async () => {
        createVault.mockResolvedValue({ id: "vault-c", name: "Client", agents: { mode: "named", agents: ["builder", "qa"] }, entries: 0, label: "Client", sharing: null });
        const onChange = vi.fn();
        render(() => <VaultPicker value="" onChange={onChange} />);
        fireEvent.click(screen.getByRole("button", { name: "New Vault" }));
        // A form in the pane, not a dialog.
        expect(screen.queryByRole("dialog")).toBeNull();
        expect(screen.getByRole("region", { name: "New Vault" })).toBeTruthy();
        fireEvent.input(screen.getByRole("textbox", { name: /Name/ }), { target: { value: "Client" } });
        fireEvent.click(screen.getByRole("radio", { name: "Named agents" }));
        fireEvent.input(screen.getByRole("textbox", { name: /Agent ids/ }), { target: { value: "builder, qa" } });
        fireEvent.click(screen.getByRole("button", { name: "Add Vault" }));
        await waitFor(() => expect(onChange).toHaveBeenCalledWith("vault-c"));
        expect(createVault).toHaveBeenCalledWith("Client", { mode: "named", agents: ["builder", "qa"] });
        expect(screen.queryByRole("region", { name: "New Vault" })).toBeNull();
    });

    it("changes the chosen Vault's name and agents, and Cancel closes the form", async () => {
        render(() => <VaultPicker value="vault-w" onChange={() => {}} />);
        fireEvent.click(screen.getByRole("button", { name: "Change Work" }));
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(screen.queryByRole("region", { name: "Change Work" })).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Change Work" }));
        fireEvent.click(screen.getByRole("radio", { name: "None" }));
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(updateVault).toHaveBeenCalled());
        expect(updateVault).toHaveBeenCalledWith("vault-w", "Work", { mode: "none" });
        await waitFor(() => expect(screen.queryByRole("region", { name: "Change Work" })).toBeNull());
    });

    it("renaming sends no agents, so access changed while the form was open stays as stored", async () => {
        render(() => <VaultPicker value="personal" onChange={() => {}} />);
        fireEvent.click(screen.getByRole("button", { name: "Change Personal" }));
        setListed(vaults.map((v) => (v.id === "personal" ? { ...v, agents: { mode: "none" as const } } : v)));
        fireEvent.input(screen.getByRole("textbox", { name: "Name" }), { target: { value: "Mine" } });
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(updateVault).toHaveBeenCalled());
        expect(updateVault).toHaveBeenCalledWith("personal", "Mine", undefined);
    });

    it("sends no agents when the access was changed and put back, or the same ids were typed another way", async () => {
        render(() => <VaultPicker value="vault-w" onChange={() => {}} />);
        fireEvent.click(screen.getByRole("button", { name: "Change Work" }));
        fireEvent.click(screen.getByRole("radio", { name: "None" }));
        fireEvent.click(screen.getByRole("radio", { name: "Named agents" }));
        fireEvent.input(screen.getByRole("textbox", { name: "Agent ids" }), { target: { value: "builder agent2-6" } });
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(updateVault).toHaveBeenCalled());
        expect(updateVault).toHaveBeenCalledWith("vault-w", "Work", undefined);
    });

    it("sends the agents when the ids were changed", async () => {
        render(() => <VaultPicker value="vault-w" onChange={() => {}} />);
        fireEvent.click(screen.getByRole("button", { name: "Change Work" }));
        fireEvent.input(screen.getByRole("textbox", { name: "Agent ids" }), { target: { value: "builder" } });
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(updateVault).toHaveBeenCalled());
        expect(updateVault).toHaveBeenCalledWith("vault-w", "Work", { mode: "named", agents: ["builder"] });
    });

    it("deletes the chosen Vault after a yes, and goes back to all of them", async () => {
        const onChange = vi.fn();
        render(() => <VaultPicker value="vault-n" onChange={onChange} />);
        fireEvent.click(screen.getByRole("button", { name: "Delete Mine only" }));
        fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
        await waitFor(() => expect(deleteVault).toHaveBeenCalledWith("vault-n"));
        await waitFor(() => expect(onChange).toHaveBeenCalledWith(""));
    });

    it("says why a Vault that still holds entries can't be deleted", async () => {
        deleteVault.mockRejectedValue(new Error("Work still holds entries: move them to another Vault, or delete them, first"));
        const onChange = vi.fn();
        render(() => <VaultPicker value="vault-w" onChange={onChange} />);
        fireEvent.click(screen.getByRole("button", { name: "Delete Work" }));
        fireEvent.click(await screen.findByRole("button", { name: "Delete" }));
        expect((await screen.findAllByRole("alert")).map((a) => a.textContent).join(" ")).toContain("still holds entries");
        expect(deleteVault).toHaveBeenCalledWith("vault-w");
        expect(onChange).not.toHaveBeenCalled();
    });

    it("lets each of the person's browser profiles keep its sign-ins in a Vault of its own, in a Vault's form", async () => {
        render(() => <VaultPicker value="vault-w" onChange={() => {}} />);
        fireEvent.click(screen.getByRole("button", { name: "Change Work" }));
        const selects = (screen.getAllByRole("combobox") as HTMLSelectElement[]).filter((el) => el.getAttribute("aria-label")?.startsWith("Vault for "));
        expect(selects.map((el) => el.getAttribute("aria-label"))).toEqual(["Vault for Personal sign-ins", "Vault for Work profile sign-ins"]);
        expect(selects[1].value).toBe("vault-w");
        expect(selects[0].value).toBe("personal");
        fireEvent.change(selects[1], { target: { value: "vault-n" } });
        await waitFor(() => expect(setSigninVault).toHaveBeenCalledWith("profile:p-1", "vault-n"));
    });
});

describe("Move to", () => {
    it("offers the other Vaults, says who may use the entry there, and moves it", async () => {
        const onClose = vi.fn();
        render(() => <VaultMoveDialog entry={entry} onClose={onClose} />);
        const select = screen.getByRole("combobox", { name: "Move to" }) as HTMLSelectElement;
        expect(Array.from(select.options).map((o) => o.value)).toEqual(["vault-w", "vault-n"]);
        expect(document.body.textContent).toContain("Only builder, agent2-6");
        fireEvent.change(select, { target: { value: "vault-n" } });
        expect(document.body.textContent).toContain("No agents: only you");
        fireEvent.click(screen.getByRole("button", { name: "Move" }));
        await waitFor(() => expect(onClose).toHaveBeenCalled());
        expect(moveEntry).toHaveBeenCalledWith("api-key-openai", "vault-n");
    });

    it("says why a move failed and stays open", async () => {
        moveEntry.mockRejectedValue(new Error("no Vault vault-w"));
        const onClose = vi.fn();
        render(() => <VaultMoveDialog entry={entry} onClose={onClose} />);
        fireEvent.click(screen.getByRole("button", { name: "Move" }));
        expect((await screen.findByRole("alert")).textContent).toContain("no Vault vault-w");
        expect(onClose).not.toHaveBeenCalled();
    });

    it("locks both buttons while it moves, and keeps the last reason on screen while it tries again", async () => {
        moveEntry.mockRejectedValueOnce("the Vault is locked");
        const onClose = vi.fn();
        render(() => <VaultMoveDialog entry={entry} onClose={onClose} />);
        const move = () => screen.getByRole("button", { name: "Move" }) as HTMLButtonElement;
        const cancel = () => screen.getByRole("button", { name: "Cancel" }) as HTMLButtonElement;
        fireEvent.click(move());
        // A reason that is not an Error is shown as it is.
        await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("the Vault is locked"));
        expect(cancel().disabled).toBe(false);
        expect(move().disabled).toBe(false);

        let answer!: () => void;
        moveEntry.mockReturnValueOnce(new Promise<void>((r) => (answer = r)));
        fireEvent.click(move());
        await waitFor(() => expect(cancel().disabled).toBe(true));
        expect(move().disabled).toBe(true);
        expect(move().getAttribute("aria-busy")).toBe("true");
        expect(screen.getByRole("alert").textContent).toBe("the Vault is locked");
        answer();
        await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    });
});

describe("a Vault's form", () => {
    it("says why a save failed, stays open with the reason while it tries again, then closes", async () => {
        updateVault.mockRejectedValueOnce(new Error("a Vault of that name exists"));
        render(() => <VaultPicker value="vault-w" onChange={() => {}} />);
        fireEvent.click(screen.getByRole("button", { name: "Change Work" }));
        const save = () => screen.getByRole("button", { name: "Save" }) as HTMLButtonElement;
        const cancel = () => screen.getByRole("button", { name: "Cancel" }) as HTMLButtonElement;
        fireEvent.click(save());
        await waitFor(() => expect(screen.getByRole("alert").textContent).toBe("a Vault of that name exists"));
        expect(screen.getByRole("region", { name: "Change Work" })).toBeTruthy();
        expect(cancel().disabled).toBe(false);

        let answer!: () => void;
        updateVault.mockReturnValueOnce(new Promise<void>((r) => (answer = r)));
        fireEvent.click(save());
        await waitFor(() => expect(cancel().disabled).toBe(true));
        expect(save().getAttribute("aria-busy")).toBe("true");
        expect(screen.getByRole("alert").textContent).toBe("a Vault of that name exists");
        answer();
        await waitFor(() => expect(screen.queryByRole("region", { name: "Change Work" })).toBeNull());
    });
});

describe("an open Vault form and the Vault picked", () => {
    const select = () => screen.getByRole("combobox", { name: "Vault" }) as HTMLSelectElement;
    const pick = (value: string) => fireEvent.change(select(), { target: { value } });
    const form = (name: string) => screen.queryByRole("region", { name: `Change ${name}` });

    /** The pane on Work, with its form open. */
    function openWork() {
        const [value, setValue] = createSignal("vault-w");
        const onChange = vi.fn(setValue);
        render(() => <VaultPicker value={value()} onChange={onChange} />);
        fireEvent.click(screen.getByRole("button", { name: "Change Work" }));
        return { onChange, elsewhere: setValue };
    }
    const nameBox = () => document.querySelector<HTMLInputElement>(".vault-editor input")!;
    const rename = (name: string) => fireEvent.input(nameBox(), { target: { value: name } });

    it("follows the picked Vault when nothing in it was changed, and closes on All Vaults", () => {
        openWork();
        pick("vault-n");
        expect(form("Work")).toBeNull();
        expect(form("Mine only")).toBeTruthy();
        expect(nameBox().value).toBe("Mine only");
        pick("");
        expect(screen.queryByRole("region", { name: /^Change / })).toBeNull();
    });

    it("asks before leaving unsaved changes, and keeps them on Keep editing", () => {
        const { onChange } = openWork();
        rename("Work, renamed");
        pick("vault-n");
        expect(onChange).not.toHaveBeenCalled();
        expect(screen.getByRole("group", { name: "Discard the changes to Work?" })).toBeTruthy();
        expect(form("Work")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
        expect(screen.queryByRole("group", { name: "Discard the changes to Work?" })).toBeNull();
        expect(select().value).toBe("vault-w");
        expect(nameBox().value).toBe("Work, renamed");
        expect(updateVault).not.toHaveBeenCalled();
    });

    it("goes to the picked Vault on Discard changes, saving nothing", () => {
        const { onChange } = openWork();
        rename("Work, renamed");
        pick("vault-n");
        fireEvent.click(screen.getByRole("button", { name: "Discard changes" }));
        expect(onChange).toHaveBeenCalledWith("vault-n");
        expect(select().value).toBe("vault-n");
        expect(form("Work")).toBeNull();
        expect(nameBox().value).toBe("Mine only");
        expect(updateVault).not.toHaveBeenCalled();
    });

    it("asks too when the pick is changed from elsewhere in the pane", () => {
        const { elsewhere } = openWork();
        rename("Work, renamed");
        elsewhere("vault-n");
        fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
        expect(select().value).toBe("vault-w");
        expect(nameBox().value).toBe("Work, renamed");
        elsewhere("vault-n");
        fireEvent.click(screen.getByRole("button", { name: "Discard changes" }));
        expect(form("Work")).toBeNull();
        expect(nameBox().value).toBe("Mine only");
    });

    const newVault = () => fireEvent.click(screen.getByRole("button", { name: "New Vault" }));
    const pencil = () => fireEvent.click(screen.getByRole("button", { name: "Change Work" }));
    const newForm = () => screen.queryByRole("region", { name: "New Vault" });
    const answer = (name: string) => fireEvent.click(screen.getByRole("button", { name }));

    it("asks before New Vault drops unsaved changes", () => {
        openWork();
        rename("Work, renamed");
        newVault();
        expect(screen.getByRole("group", { name: "Discard the changes to Work?" })).toBeTruthy();
        expect(nameBox().value).toBe("Work, renamed");
        answer("Keep editing");
        expect(nameBox().value).toBe("Work, renamed");
        newVault();
        answer("Discard changes");
        expect(newForm()).toBeTruthy();
        expect(nameBox().value).toBe("");
        expect(updateVault).not.toHaveBeenCalled();
    });

    it("turns a question about the pick into one about New Vault, and opens the new form on Discard", () => {
        const { onChange } = openWork();
        rename("Work, renamed");
        pick("vault-n");
        newVault();
        expect(select().value).toBe("vault-w");
        answer("Discard changes");
        expect(newForm()).toBeTruthy();
        expect(onChange).not.toHaveBeenCalled();
    });

    it("leaves the open Vault's form alone on its own pencil, after the list is read again too", () => {
        openWork();
        rename("Work, renamed");
        setListed(vaults.map((v) => ({ ...v })));
        pencil();
        expect(nameBox().value).toBe("Work, renamed");
        expect(screen.queryByRole("group", { name: "Discard the changes to Work?" })).toBeNull();
    });

    it("asks before the pencil drops what is typed for a new Vault", () => {
        const [value, setValue] = createSignal("vault-w");
        render(() => <VaultPicker value={value()} onChange={setValue} />);
        newVault();
        rename("Travel");
        pencil();
        expect(screen.getByRole("group", { name: "Discard the new Vault?" })).toBeTruthy();
        answer("Keep editing");
        expect(nameBox().value).toBe("Travel");
        newVault();
        expect(nameBox().value).toBe("Travel");
        pencil();
        answer("Discard changes");
        expect(form("Work")).toBeTruthy();
        expect(nameBox().value).toBe("Work");
        expect(createVault).not.toHaveBeenCalled();
    });

    it("keeps what is typed for a new Vault when the picked one is deleted", async () => {
        const onChange = vi.fn();
        render(() => <VaultPicker value="vault-n" onChange={onChange} />);
        newVault();
        rename("Travel");
        fireEvent.click(screen.getByRole("button", { name: "Delete Mine only" }));
        answer("Delete");
        await waitFor(() => expect(onChange).toHaveBeenCalledWith(""));
        expect(nameBox().value).toBe("Travel");
    });

    it("closes, with its Save and any question, when its Vault is gone", () => {
        openWork();
        rename("Work, renamed");
        pick("vault-n");
        setListed(vaults.filter((v) => v.id !== "vault-w"));
        expect(form("Work")).toBeNull();
        expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
        expect(screen.queryByRole("group", { name: "Discard the changes to Work?" })).toBeNull();
    });
});
