// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The ticks of one computer's row (docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md): what each switch
// sends, that Drive needs Watch, and that a refusal is shown in the panel.

import type { LanComputerInfo } from "@/types/rpc/LanComputerInfo";
import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import { t } from "@/app/i18n/i18n";
import { GrantPanel, type Computers } from "./lan-computers";
import type { PairingActor } from "./lan-pairing-actor";
import { PairedRow } from "./lan-pairing-row";
import type { Pairing } from "./lan-pairing-state";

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
    const view = render(() => <GrantPanel c={c} computers={computers} />);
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

    it("names the computer, also where its row is headed with the person's name", () => {
        const c = computer({ relation: "own" });
        const computers: Computers = { all: () => [c], blocked: () => false, byInstall: () => c, set: vi.fn(async () => {}) };
        const p = { install_id: "i1", nickname: "", name: "Ana", host: "study-pc", relation: "own", made: "code", shared: [], shared_with_me: [], last_seen_at: 0 } as unknown as Pairing;
        const view = render(() => <PairedRow p={p} actor={{} as PairingActor} computers={computers} />);
        fireEvent.click(view.getByRole("button", { name: /May do here/ }));
        expect(view.getByText("What may study-pc do here?")).toBeTruthy();
        expect(view.queryByText("What may Ana do here?")).toBeNull();
    });

    it("shows what each switch gives away under it, with no hover, and says it with the switch", () => {
        const { watch, drive } = panel(computer({ watch: true }));
        const noteOf = (el: HTMLElement) => document.getElementById(el.getAttribute("aria-describedby") ?? "");
        // The compact form row's `hint` is the part that is always on screen; a `description` would be behind a hover.
        expect(noteOf(watch)?.classList.contains("ui-field-hint")).toBe(true);
        expect(noteOf(drive)?.classList.contains("ui-field-hint")).toBe(true);
        expect(noteOf(watch)?.textContent).toBe(t("lanComputers.watchNote"));
        expect(noteOf(drive)?.textContent).toBe(t("lanComputers.driveNote"));
        expect(watch.closest(".ui-field--compact")).toBeTruthy();
    });

    it("asks before adding Drive, with the switch off until it is allowed", () => {
        const { view, set, drive } = panel(computer({ watch: true }));
        fireEvent.click(drive);
        expect(view.getByText("Let study-pc drive agents here?")).toBeTruthy();
        expect(view.getByTestId("lan-computer-grants").textContent).toContain("A native agent runs commands on this computer");
        expect(drive.getAttribute("aria-checked")).toBe("false");
        expect(set).not.toHaveBeenCalled();

        fireEvent.click(view.getByRole("button", { name: "Cancel" }));
        expect(view.queryByText("Let study-pc drive agents here?")).toBeNull();
        fireEvent.click(drive);
        fireEvent.click(drive);
        expect(view.queryByText("Let study-pc drive agents here?")).toBeNull();
        expect(set).not.toHaveBeenCalled();

        fireEvent.click(drive);
        fireEvent.click(view.getByRole("button", { name: "Allow driving" }));
        expect(set).toHaveBeenCalledWith(expect.anything(), true, true);
    });

    it("brings the Drive question into view, so its buttons are not below the panel's edge", async () => {
        // Frames an earlier test left queued run first.
        await new Promise((done) => requestAnimationFrame(done));
        const seen: unknown[] = [];
        const before = Element.prototype.scrollIntoView;
        Element.prototype.scrollIntoView = function (this: Element, how?: boolean | ScrollIntoViewOptions) {
            seen.push([this.textContent?.includes("Allow driving"), how]);
        };
        try {
            const { drive } = panel(computer({ watch: true }));
            fireEvent.click(drive);
            await new Promise((done) => requestAnimationFrame(done));
            expect(seen).toEqual([[true, { block: "nearest" }]]);
        } finally {
            Element.prototype.scrollIntoView = before;
        }
    });

    it("unticks Drive at once, and unticking Watch takes Drive with it", () => {
        const on = panel(computer({ watch: true, drive: true }));
        fireEvent.click(on.drive);
        expect(on.set).toHaveBeenCalledWith(expect.anything(), true, false);
        cleanup();
        const both = panel(computer({ watch: true, drive: true }));
        fireEvent.click(both.watch);
        expect(both.set).toHaveBeenCalledWith(expect.anything(), false, false);
    });

    it("says in one line why a ticked computer cannot watch yet", () => {
        const lines = {
            away: "study-pc can't be reached now. It is told when it is back.",
            too_old: "Update AgentMux on study-pc to watch this computer.",
            unreached: "study-pc can't be reached now. It is told when it is back.",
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
