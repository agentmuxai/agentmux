// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const world = vi.hoisted(() => ({ canPair: true, peers: [{ install_id: "amx-pat" }] as unknown[] }));
vi.mock("@/app/lan-pairing/lan-pairing-state", () => ({ pairingAvailable: () => world.canPair }));
vi.mock("@/app/store/global", () => ({ lanInstancesAtom: () => world.peers }));

import { hostPopoverOpenRequests } from "@/app/statusbar/host-popover-request";
import { SwarmPairingLink } from "./swarm-pairing-link";

afterEach(() => {
    cleanup();
    world.canPair = true;
    world.peers = [{ install_id: "amx-pat" }];
});

describe("SwarmPairingLink", () => {
    it("points at the network panel and asks the status bar to open it", () => {
        render(() => <SwarmPairingLink />);
        const before = hostPopoverOpenRequests();
        fireEvent.click(screen.getByRole("button", { name: "Pair a machine: open the network panel" }));
        expect(hostPopoverOpenRequests()).toBe(before + 1);
    });

    it("is not there where the window cannot pair, or with no other machine on the network", () => {
        world.canPair = false;
        render(() => <SwarmPairingLink />);
        expect(screen.queryByTestId("swarm-pairing-link")).toBeNull();
        cleanup();
        world.canPair = true;
        world.peers = [];
        render(() => <SwarmPairingLink />);
        expect(screen.queryByTestId("swarm-pairing-link")).toBeNull();
    });
});
