// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { pairKind } from "@/app/lan-pairing/pair-choice";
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
        fireEvent.click(screen.getByRole("button", { name: "Pair a computer: open the network panel" }));
        expect(hostPopoverOpenRequests()).toBe(before + 1);
        expect(pairKind()).toBe("computer");
    });

    it("is in the accent colour, so it draws the eye", () => {
        render(() => <SwarmPairingLink />);
        expect(screen.getByRole("button", { name: "Pair a computer: open the network panel" }).className).toContain("ui-tone-accent");
    });

    it("is not there where the window cannot pair, or with no other computer on the network", () => {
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
