// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Settings > Devices > Paired machines (docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md section 8). */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createPairingState, type PairingAction, type PairingList } from "@/app/lan-pairing/lan-pairing-state";
import { PairedMachines } from "./paired-machines";

vi.mock("@/app/store/agent-names", () => ({
    followAgentNames: () => {},
    agentRoster: () => [{ id: "uid-ada", slug: "demo-ada", name: "Demo Ada" }],
}));

afterEach(cleanup);

const pat = { install_id: "amx-pat", host: "pats-laptop", person_id: "loc:2", name: "Pat", nickname: "", relation: "other" as const, made: "code" as const, paired_at: 1, last_seen_at: 1, shared: [], shared_with_me: [] };

function open(list: Partial<PairingList>, fail?: string) {
    const calls: PairingAction[] = [];
    const act = vi.fn(async (args: PairingAction) => {
        calls.push(args);
        if (args.action === "list") return { me: { install_id: "amx-me", person_id: "loc:1", name: "Sam" }, sessions: [], pairings: [], refusals: [], legacy: [], ...list };
        if (fail) throw new Error(fail);
        return {};
    });
    render(() => <PairedMachines state={createPairingState(act, false)} />);
    return calls;
}

describe("Paired machines", () => {
    it("says so when none is paired, and shows the name this machine's person pairs with", async () => {
        open({});
        expect(await screen.findByText("No computers paired by code yet.")).toBeTruthy();
        expect((screen.getByLabelText("The name other people see when you pair") as HTMLInputElement).value).toBe("Sam");
    });

    it("keeps the person's name for pairing only once it is changed", async () => {
        const calls = open({});
        const box = (await screen.findByLabelText("The name other people see when you pair")) as HTMLInputElement;
        const save = screen.getByRole("button", { name: "Save" }) as HTMLButtonElement;
        expect(save.disabled).toBe(true);
        fireEvent.input(box, { target: { value: "Sam R" } });
        expect(save.disabled).toBe(false);
        fireEvent.click(save);
        await waitFor(() => expect(calls.find((c) => c.action === "rename_me")).toMatchObject({ name: "Sam R" }));
    });

    it("lists a paired machine and unpairs it from a panel in its row", async () => {
        const calls = open({ pairings: [pat] });
        fireEvent.click(await screen.findByRole("button", { name: "Unpair" }));
        expect(screen.getByRole("group", { name: "Unpair Pat?" })).toBeTruthy();
        fireEvent.click(screen.getAllByRole("button", { name: "Unpair" }).pop()!);
        await waitFor(() => expect(calls.find((c) => c.action === "unpair")).toMatchObject({ install_id: "amx-pat" }));
    });

    it("reads the list again while it is open, so when a computer was last seen stays true", async () => {
        vi.useFakeTimers();
        try {
            const calls = open({ pairings: [pat] });
            const reads = () => calls.filter((c) => c.action === "list").length;
            await vi.advanceTimersByTimeAsync(0);
            const before = reads();
            await vi.advanceTimersByTimeAsync(15_000);
            expect(reads()).toBeGreaterThan(before);
        } finally {
            vi.useRealTimers();
        }
    });

    it("says what is shared by the agent's name", async () => {
        open({ pairings: [{ ...pat, shared: ["demo-ada"] }] as PairingList["pairings"] });
        expect((await screen.findByTestId("lan-pair-shared")).textContent).toContain("Demo Ada");
    });

    it("offers no Share here: sharing is chosen where the agents are", async () => {
        open({ pairings: [pat] });
        await screen.findByTestId("lan-pair-row");
        expect(screen.queryByRole("button", { name: "Share" })).toBeNull();
    });

    it("says why when the list cannot be read", async () => {
        const act = vi.fn(async () => {
            throw new Error("This window cannot pair machines.");
        });
        render(() => <PairedMachines state={createPairingState(act, false)} />);
        expect((await screen.findByRole("alert")).textContent).toContain("cannot pair machines");
    });
});
