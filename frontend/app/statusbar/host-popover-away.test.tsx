// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The host popover's AgentMux Away block: off until the person turns it on, a code only from "Pair a browser", Disconnect per browser. */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/store/global", async () => {
    const { createSignal } = await import("solid-js");
    const [settings, setSettings] = createSignal<Record<string, unknown>>({});
    return { settingsAtom: settings, __setSettings: setSettings };
});
const rpc = vi.hoisted(() => ({
    SetConfigCommand: vi.fn(async (_c: unknown, _d: unknown): Promise<unknown> => ({})),
    AwayOfferCommand: vi.fn(async (_c: unknown): Promise<unknown> => ({ code: "ABCD-EFGH", expires_at: Date.now() + 120_000 })),
    AwayPairingsCommand: vi.fn(async (_c: unknown): Promise<unknown> => ({ pairings: [] })),
    AwayRevokeCommand: vi.fn(async (_c: unknown, _d: unknown): Promise<unknown> => undefined),
    AwayConfirmCommand: vi.fn(async (_c: unknown, _d: unknown): Promise<unknown> => undefined),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: { tab: true } }));

import * as global from "@/store/global";
import { AwayRows } from "./host-popover-away";

const setSettings = (global as unknown as { __setSettings: (s: Record<string, unknown>) => void }).__setSettings;
const pairing = (id: string, createdMs: number, revoked = false, rest: { check_code?: string | null; confirmed?: boolean } = {}) => ({
    pairing_id: id,
    created_ms: createdMs,
    revoked,
    check_code: rest.check_code ?? null,
    confirmed: rest.confirmed ?? false,
});
const CODE = "0123 4567 8901 2345 6789 0123";

describe("AgentMux Away in the host popover", () => {
    beforeEach(() => {
        setSettings({});
        for (const fn of Object.values(rpc)) fn.mockClear();
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [] }));
    });
    afterEach(cleanup);

    it("is off by default: the switch is there and nothing can be paired", () => {
        render(() => <AwayRows />);
        expect(screen.getByRole("switch", { name: "Allow AgentMux Away" })).toBeInTheDocument();
        expect(screen.queryByTestId("away-pair")).not.toBeInTheDocument();
        expect(rpc.AwayPairingsCommand).not.toHaveBeenCalled();
        expect(rpc.AwayOfferCommand).not.toHaveBeenCalled();
    });

    it("turning the switch on writes the setting, and shows what the person can do next", async () => {
        render(() => <AwayRows />);
        fireEvent.click(screen.getByRole("switch", { name: "Allow AgentMux Away" }));
        await waitFor(() => expect(rpc.SetConfigCommand).toHaveBeenCalledWith({ tab: true }, { "away:allow": true }));
        setSettings({ "away:allow": true });
        expect(await screen.findByTestId("away-pair")).toBeInTheDocument();
        await waitFor(() => expect(rpc.AwayPairingsCommand).toHaveBeenCalled());
    });

    it("shows the code only after Pair a browser, and no code is made before", async () => {
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        expect(screen.queryByTestId("away-code")).not.toBeInTheDocument();
        expect(rpc.AwayOfferCommand).not.toHaveBeenCalled();
        fireEvent.click(await screen.findByTestId("away-pair"));
        const shown = await screen.findByTestId("away-code");
        expect(shown).toHaveTextContent("ABCD-EFGH");
        expect(rpc.AwayOfferCommand).toHaveBeenCalledTimes(1);
    });

    it("counts down the code's time, and drops it when the time is up", async () => {
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            rpc.AwayOfferCommand.mockImplementationOnce(async () => ({ code: "WXYZ-2345", expires_at: Date.now() + 1000 }));
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            fireEvent.click(await screen.findByTestId("away-pair"));
            expect(await screen.findByTestId("away-code")).toHaveTextContent("Time left: 0:01");
            await vi.advanceTimersByTimeAsync(1500);
            await waitFor(() => expect(screen.queryByTestId("away-code")).not.toBeInTheDocument());
        } finally {
            vi.useRealTimers();
        }
    });

    it("lists the paired browsers (not a disconnected one), and Disconnect ends that one and reads the list again", async () => {
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing("a".repeat(32), 1_700_000_000_000), pairing("b".repeat(32), 1_700_000_100_000, true)] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        const rows = await screen.findAllByTestId("away-paired");
        expect(rows).toHaveLength(1);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [] }));
        fireEvent.click(screen.getByTestId("away-disconnect"));
        await waitFor(() => expect(rpc.AwayRevokeCommand).toHaveBeenCalledWith({ tab: true }, { pairing_id: "a".repeat(32) }));
        await waitFor(() => expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument());
    });

    it("shows an unconfirmed pairing's check code in six groups, and nothing to confirm until the browser has a key", async () => {
        const id = "d".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000)] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        expect(await screen.findByTestId("away-check")).toHaveTextContent("Waiting for the browser to finish pairing");
        expect(screen.queryByTestId("away-matches")).not.toBeInTheDocument();
    });

    it("shows an unconfirmed pairing's check code in six groups with what to do about it", async () => {
        const id = "k".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000, false, { check_code: CODE })] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        expect(await screen.findByTestId("away-check-code")).toHaveTextContent(CODE);
        expect(screen.getByTestId("away-check")).toHaveTextContent("Compare all six groups");
        expect(screen.getByTestId("away-check")).toHaveTextContent("can't see your agents yet");
    });

    it("It matches confirms the code the panel showed, and a confirmed pairing shows no check panel", async () => {
        const id = "e".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000, false, { check_code: CODE })] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        const matches = await screen.findByTestId("away-matches");
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000, false, { check_code: CODE, confirmed: true })] }));
        fireEvent.click(matches);
        await waitFor(() => expect(rpc.AwayConfirmCommand).toHaveBeenCalledWith({ tab: true }, { pairing_id: id, code: CODE }));
        await waitFor(() => expect(screen.queryByTestId("away-check")).not.toBeInTheDocument());
        expect(screen.getByTestId("away-paired")).toBeInTheDocument();
    });

    it("It doesn't match disconnects the pairing without confirming it, says what it does, and logs a warning", async () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const id = "g".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000, false, { check_code: CODE })] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [] }));
        expect(await screen.findByTestId("away-check")).toHaveTextContent("the pairing is disconnected and you can pair again");
        fireEvent.click(await screen.findByTestId("away-no-match"));
        await waitFor(() => expect(rpc.AwayRevokeCommand).toHaveBeenCalledWith({ tab: true }, { pairing_id: id }));
        expect(rpc.AwayConfirmCommand).not.toHaveBeenCalled();
        expect(warn).toHaveBeenCalledWith(expect.stringContaining("do not match"), id);
        await waitFor(() => expect(screen.queryByTestId("away-check")).not.toBeInTheDocument());
        warn.mockRestore();
    });

    it("shows no check panel for a disconnected pairing, whatever it holds", async () => {
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing("m".repeat(32), 1_700_000_000_000, true, { check_code: CODE })] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        await waitFor(() => expect(rpc.AwayPairingsCommand).toHaveBeenCalled());
        expect(screen.queryByTestId("away-check")).not.toBeInTheDocument();
        expect(screen.queryByTestId("away-matches")).not.toBeInTheDocument();
    });

    it("shows a refused confirmation in plain words and keeps the panel", async () => {
        const id = "h".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000, false, { check_code: CODE })] }));
        rpc.AwayConfirmCommand.mockImplementationOnce(async () => {
            throw new Error("FORBIDDEN: the code changed; compare the new one");
        });
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        fireEvent.click(await screen.findByTestId("away-matches"));
        const error = await screen.findByTestId("away-error");
        expect(error).toHaveTextContent("the code changed; compare the new one");
        expect(error).not.toHaveTextContent("FORBIDDEN");
        expect(screen.getByTestId("away-check")).toBeInTheDocument();
    });

    it("shows a refusal in plain words, without the class prefix", async () => {
        rpc.AwayOfferCommand.mockImplementationOnce(async () => {
            throw new Error("FORBIDDEN: this computer is not signed in to AgentMux Cloud as you, so it cannot pair a browser");
        });
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        fireEvent.click(await screen.findByTestId("away-pair"));
        const error = await screen.findByTestId("away-error");
        expect(error).toHaveTextContent("this computer is not signed in to AgentMux Cloud as you");
        expect(error).not.toHaveTextContent("FORBIDDEN");
        expect(screen.queryByTestId("away-code")).not.toBeInTheDocument();
    });

    it("drops a code that comes back after the switch was turned off", async () => {
        let release: (v: unknown) => void = () => {};
        rpc.AwayOfferCommand.mockImplementationOnce(() => new Promise((r) => (release = r)));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        fireEvent.click(await screen.findByTestId("away-pair"));
        setSettings({});
        await waitFor(() => expect(screen.queryByTestId("away-pair")).not.toBeInTheDocument());
        release({ code: "LATE-CODE", expires_at: Date.now() + 120_000 });
        await Promise.resolve();
        setSettings({ "away:allow": true });
        await screen.findByTestId("away-pair");
        expect(screen.queryByTestId("away-code")).not.toBeInTheDocument();
    });

    it("turning the switch off clears the code and the list at once", async () => {
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing("c".repeat(32), 1_700_000_000_000)] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        fireEvent.click(await screen.findByTestId("away-pair"));
        expect(await screen.findByTestId("away-code")).toBeInTheDocument();
        expect(await screen.findByTestId("away-paired")).toBeInTheDocument();
        setSettings({});
        await waitFor(() => expect(screen.queryByTestId("away-code")).not.toBeInTheDocument());
        expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument();
        expect(screen.queryByTestId("away-pair")).not.toBeInTheDocument();
    });

    it("shows why the switch failed under it", async () => {
        rpc.SetConfigCommand.mockImplementationOnce(async () => {
            throw new Error("FORBIDDEN: only the person at this computer can change this");
        });
        render(() => <AwayRows />);
        fireEvent.click(screen.getByRole("switch", { name: "Allow AgentMux Away" }));
        expect(await screen.findByTestId("away-switch-error")).toHaveTextContent("only the person at this computer can change this");
    });

    it("keeps reading the list while a pairing waits for the browser's key, and stops once none does", async () => {
        vi.useFakeTimers();
        try {
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing("p1", 1)] }));
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await vi.advanceTimersByTimeAsync(0);
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(1);
            await vi.advanceTimersByTimeAsync(10_000);
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(2);
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing("p1", 1, false, { check_code: CODE })] }));
            await vi.advanceTimersByTimeAsync(10_000);
            expect(screen.getByTestId("away-check-code")).toHaveTextContent(CODE);
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(3);
            await vi.advanceTimersByTimeAsync(60_000);
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(3);
        } finally {
            vi.useRealTimers();
        }
    });

    it("stops that reading when AgentMux Away is turned off", async () => {
        vi.useFakeTimers();
        try {
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing("p1", 1)] }));
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await vi.advanceTimersByTimeAsync(0);
            setSettings({});
            await vi.advanceTimersByTimeAsync(60_000);
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(1);
        } finally {
            vi.useRealTimers();
        }
    });
});
