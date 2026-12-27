// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The ticks of one computer's row (docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md): what each switch
// sends, that Drive needs Watch, and that a refusal is shown in the panel.

import type { LanComputerInfo } from "@/types/rpc/LanComputerInfo";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GrantPanel, type Computers } from "./lan-computers";

vi.mock("@/app/store/domain-store", () => ({
    createDomainStore: () => ({ data: () => null, follow: () => {}, refresh: async () => {} }),
}));
vi.mock("@/app/store/global", () => ({ lanInstancesAtom: () => [] }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

afterEach(cleanup);

const computer = (over: Partial<LanComputerInfo> = {}): LanComputerInfo => ({
    install_id: "i1",
    name: "study-pc",
    relation: "account",
    fingerprint: "3f9a 21c4",
    same_name: false,
    on_network: true,
    watch: false,
    drive: false,
    ...over,
});

function panel(c: LanComputerInfo, over: Partial<Computers> = {}) {
    const set = vi.fn(async () => {});
    const computers: Computers = { all: () => [c], blocked: () => false, byInstall: () => c, set, ...over };
    const view = render(() => <GrantPanel c={c} name={c.name} computers={computers} />);
    const [watch, drive] = view.getAllByRole("switch") as HTMLButtonElement[];
    return { view, set, watch, drive };
}

describe("a computer's ticks", () => {
    it("asks what that computer may do, with Drive closed until Watch is on", () => {
        const { view, set, watch, drive } = panel(computer());
        expect(view.getByText("What may study-pc do here?")).toBeTruthy();
        expect(watch.getAttribute("aria-checked")).toBe("false");
        expect(drive.disabled).toBe(true);
        fireEvent.click(watch);
        expect(set).toHaveBeenCalledWith(expect.objectContaining({ install_id: "i1" }), true, false);
    });

    it("adds Drive to Watch, and unticking Watch takes Drive with it", () => {
        const on = panel(computer({ watch: true }));
        fireEvent.click(on.drive);
        expect(on.set).toHaveBeenCalledWith(expect.anything(), true, true);
        cleanup();
        const both = panel(computer({ watch: true, drive: true }));
        fireEvent.click(both.watch);
        expect(both.set).toHaveBeenCalledWith(expect.anything(), false, false);
    });

    it("says in one line why a ticked computer cannot watch yet", () => {
        const lines = {
            away: "study-pc is not on the network now. It connects when it is back.",
            too_old: "Update AgentMux on study-pc to watch this computer.",
            unreached: "study-pc could not be told yet. It is tried again.",
            not_listening: "This computer is not listening for viewers yet, so nothing can connect to it.",
        };
        for (const [why_not, line] of Object.entries(lines)) {
            const { view } = panel(computer({ watch: true, why_not }));
            expect(view.getByTestId("lan-computer-why-not").textContent).toBe(line);
            cleanup();
        }
        expect(panel(computer({ watch: true })).view.queryByTestId("lan-computer-why-not")).toBeNull();
    });

    it("says when every computer is blocked, and shows why a change was refused", async () => {
        const refused = vi.fn(async () => {
            throw new Error("That computer is not one of yours.");
        });
        const { view, watch } = panel(computer(), { blocked: () => true, set: refused });
        expect(view.getByText("Every computer is blocked from watching here.")).toBeTruthy();
        fireEvent.click(watch);
        expect(await view.findByText("That computer is not one of yours.")).toBeTruthy();
    });
});
