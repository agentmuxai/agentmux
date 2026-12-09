// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** "Pair" in the network panel: a computer or a mobile device, never one taken for the other. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LanInstance } from "@/types/rpc/LanInstance";
import { setPairKind } from "@/app/lan-pairing/pair-choice";
import { createPairingState, type Pairing, type PairingAction, type PairingList } from "@/app/lan-pairing/lan-pairing-state";
import { PairChooser } from "./PairChooser";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

afterEach(() => {
    cleanup();
    setPairKind(null);
});

const ME = { install_id: "amx-me", person_id: "loc:1", name: "Sam" };

const PAT: Pairing = {
    install_id: "amx-pat",
    host: "pats-laptop",
    person_id: "loc:2",
    name: "Pat",
    nickname: "",
    relation: "other",
    made: "code",
    paired_at: 1_700_000_000,
    last_seen_at: 1_700_000_000,
    shared: [],
    shared_with_me: [],
};

function chooser(opts: { peers?: Partial<LanInstance>[]; pairings?: Pairing[]; mobile?: boolean; computers?: boolean; list?: "pending" | "fails"; askFails?: boolean } = {}) {
    const list: PairingList = { me: ME, sessions: [], pairings: opts.pairings ?? [], refusals: [], legacy: [] };
    const calls: PairingAction[] = [];
    const act = vi.fn(async (args: PairingAction) => {
        calls.push(args);
        if (args.action === "list" && opts.list === "pending") return new Promise(() => {});
        if (args.action === "list" && opts.list === "fails") throw new Error("srv is down");
        if (args.action === "ask" && opts.askFails) throw new Error("newbox is not answering");
        return args.action === "list" ? list : {};
    });
    const pairing = opts.computers === false ? undefined : createPairingState(act, false);
    render(() => (
        <PairChooser
            pairing={pairing}
            lanInstances={() => (opts.peers ?? []) as LanInstance[]}
            canPairMobile={() => opts.mobile !== false}
            lanDiscoveryEnabled={() => true}
        />
    ));
    return { calls };
}

const NEW_BOX = { install_id: "amx-new", hostname: "newbox", address: "192.0.2.9", os: "linux" };

describe("the Pair block", () => {
    it("offers two different things, each with one line saying what it is", async () => {
        chooser();
        expect(await screen.findByRole("button", { name: "Pair a computer" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Pair a mobile device" })).toBeTruthy();
        const text = screen.getByTestId("pair-choice").textContent ?? "";
        expect(text).toContain("Another computer running AgentMux.");
        expect(text).toContain("A phone or tablet with the AgentMux app.");
    });

    it("keeps Pair a computer in the accent colour always, and says how many are waiting only while one is", async () => {
        chooser({ peers: [NEW_BOX] });
        const button = await screen.findByTestId("pair-choice-computer");
        await waitFor(() => expect(button.hasAttribute("data-waiting")).toBe(true));
        expect(screen.getByTestId("pair-choice-count").textContent).toBe("1 on this network");
        expect(button.className).toContain("ui-tone-accent");
        cleanup();
        chooser({ peers: [] });
        const calm = await screen.findByTestId("pair-choice-computer");
        expect(calm.hasAttribute("data-waiting")).toBe(false);
        expect(screen.queryByTestId("pair-choice-count")).toBeNull();
        expect(calm.className).toContain("ui-tone-accent");
    });

    it("lists the computers that can be asked and asks the one the person presses", async () => {
        const { calls } = chooser({
            peers: [NEW_BOX, { install_id: "amx-pat", hostname: "pats-laptop", address: "192.0.2.5" }, { install_id: "", hostname: "old-host", address: "192.0.2.7" }],
            pairings: [PAT],
        });
        fireEvent.click(await screen.findByRole("button", { name: "Pair a computer" }));
        expect(screen.getAllByTestId("lan-pair-askable")).toHaveLength(1);
        fireEvent.click(screen.getByRole("button", { name: "Pair with newbox" }));
        await waitFor(() => expect(calls.find((c) => c.action === "ask")).toMatchObject({ install_id: "amx-new" }));
    });

    it("offers no Pair button, and does not say the network is empty, before the list of pairings has been read", async () => {
        chooser({ peers: [NEW_BOX, { install_id: "amx-pat", hostname: "pats-laptop", address: "192.0.2.5" }], pairings: [PAT], list: "pending" });
        fireEvent.click(await screen.findByRole("button", { name: "Pair a computer" }));
        expect(screen.queryByTestId("lan-pair-askable")).toBeNull();
        expect(screen.queryByTestId("lan-pair-none")).toBeNull();
        expect(screen.getByTestId("pair-choice-computer").hasAttribute("data-waiting")).toBe(false);
    });

    it("offers no Pair button, and says it is unavailable, when the list of pairings cannot be read", async () => {
        chooser({ peers: [NEW_BOX], list: "fails" });
        fireEvent.click(await screen.findByRole("button", { name: "Pair a computer" }));
        expect((await screen.findByRole("alert")).textContent).toContain("not available");
        expect(screen.queryByTestId("lan-pair-askable")).toBeNull();
        expect(screen.queryByTestId("lan-pair-none")).toBeNull();
    });

    it("keeps the flow open and shows the reason when asking a computer is refused, and closes it when the ask goes out", async () => {
        chooser({ peers: [NEW_BOX], askFails: true });
        fireEvent.click(await screen.findByRole("button", { name: "Pair a computer" }));
        fireEvent.click(screen.getByRole("button", { name: "Pair with newbox" }));
        expect((await screen.findByTestId("pair-flow-error")).textContent).toContain("newbox is not answering");
        expect(screen.getByTestId("pair-flow-computer")).toBeTruthy();
        cleanup();
        setPairKind(null);
        chooser({ peers: [NEW_BOX] });
        fireEvent.click(await screen.findByRole("button", { name: "Pair a computer" }));
        fireEvent.click(screen.getByRole("button", { name: "Pair with newbox" }));
        await waitFor(() => expect(screen.queryByTestId("pair-flow-computer")).toBeNull());
    });

    it("says so when no other computer is on the network", async () => {
        chooser();
        fireEvent.click(await screen.findByRole("button", { name: "Pair a computer" }));
        expect((await screen.findByTestId("lan-pair-none")).textContent).toContain("No other computer running AgentMux");
    });

    it("says which kind each flow is, and links to the other", async () => {
        chooser({ peers: [NEW_BOX] });
        fireEvent.click(await screen.findByRole("button", { name: "Pair a computer" }));
        expect(screen.getByTestId("pair-flow-computer").textContent).toContain("Pairing a computer:");
        fireEvent.click(screen.getByTestId("pair-other-mobile"));
        expect(screen.queryByTestId("pair-flow-computer")).toBeNull();
        expect(screen.getByTestId("pair-device")).toBeTruthy();
        expect(screen.getByTestId("pair-choice").textContent).toContain("Pairing a mobile device:");
        expect(screen.getByTestId("pair-other-computer").className).toContain("ui-tone-accent");
        fireEvent.click(screen.getByTestId("pair-other-computer"));
        expect(screen.getByTestId("pair-flow-computer")).toBeTruthy();
        expect(screen.queryByTestId("pair-device")).toBeNull();
    });

    it("shows only the kinds this window can pair", async () => {
        chooser({ computers: false });
        expect(await screen.findByRole("button", { name: "Pair a mobile device" })).toBeTruthy();
        expect(screen.queryByRole("button", { name: /^Pair a computer/ })).toBeNull();
        cleanup();
        chooser({ mobile: false });
        expect(await screen.findByRole("button", { name: "Pair a computer" })).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Pair a mobile device" })).toBeNull();
    });
});
