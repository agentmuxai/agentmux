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
    ViewerStopWatchingCommand: vi.fn(async (_c: unknown, _d: unknown): Promise<unknown> => ({ feeds_closed: 0 })),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: { tab: true } }));

import * as global from "@/store/global";
import { AwayRows } from "./host-popover-away";
import { SETTLE_MS, WAITING_MS } from "./host-popover-away-state";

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

    it("is off by default: the switch is there and nothing can be paired", async () => {
        render(() => <AwayRows />);
        expect(screen.getByRole("switch", { name: "Allow AgentMux Away" })).toBeInTheDocument();
        expect(screen.queryByTestId("away-pair")).not.toBeInTheDocument();
        // The list is read (srv answers without the cloud when nothing was ever paired); no code is made.
        await waitFor(() => expect(rpc.AwayPairingsCommand).toHaveBeenCalled());
        expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument();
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

    it("keeps reading the list, slowly, while a pairing is live, so the check code appears by itself", async () => {
        const id = "w".repeat(32);
        let answers = [pairing(id, 1_700_000_000_000)];
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: answers }));
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            expect(await screen.findByTestId("away-check")).toHaveTextContent("Waiting for the browser to finish pairing");
            const first = rpc.AwayPairingsCommand.mock.calls.length;
            // Not before the slower interval.
            await vi.advanceTimersByTimeAsync(WAITING_MS - 1000);
            expect(rpc.AwayPairingsCommand.mock.calls.length).toBe(first);
            // The browser sends its key: the next read shows the code, with no reopening.
            answers = [pairing(id, 1_700_000_000_000, false, { check_code: CODE })];
            await vi.advanceTimersByTimeAsync(1500);
            expect(await screen.findByTestId("away-check-code")).toHaveTextContent(CODE);
            // Still live: still read, so the browser ending it shows here.
            answers = [];
            await vi.advanceTimersByTimeAsync(WAITING_MS);
            await waitFor(() => expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument());
        } finally {
            vi.useRealTimers();
        }
    });

    it("takes a confirmed pairing the browser ended off the list, and then reads no more", async () => {
        const id = "x".repeat(32);
        let answers = [pairing(id, 1_700_000_000_000, false, { confirmed: true })];
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: answers }));
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await screen.findByTestId("away-paired");
            // The browser ends it: the cloud lists it revoked, and the next read takes it off.
            answers = [pairing(id, 1_700_000_000_000, true, { confirmed: true })];
            await vi.advanceTimersByTimeAsync(WAITING_MS);
            await waitFor(() => expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument());
            const n = rpc.AwayPairingsCommand.mock.calls.length;
            await vi.advanceTimersByTimeAsync(WAITING_MS * 3);
            expect(rpc.AwayPairingsCommand.mock.calls.length).toBe(n);
            // A pairing that waits, then the switch goes off: the reading ends with it.
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing("y".repeat(32), 1_700_000_000_000)] }));
            setSettings({ "away:allow": false });
            setSettings({ "away:allow": true });
            await screen.findByTestId("away-check");
            setSettings({ "away:allow": false });
            const m = rpc.AwayPairingsCommand.mock.calls.length;
            await vi.advanceTimersByTimeAsync(WAITING_MS * 3);
            expect(rpc.AwayPairingsCommand.mock.calls.length).toBe(m);
        } finally {
            vi.useRealTimers();
        }
    });

    it("shows the check code as two halves of three groups, with room under the panel and a larger target on each button", async () => {
        const id = "h".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000, false, { check_code: CODE })] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        const code = await screen.findByTestId("away-check-code");
        // Still the whole code, spaces and all.
        expect(code.textContent).toBe(CODE);
        const [a, b] = Array.from(code.querySelectorAll("span")) as HTMLElement[];
        expect(a.textContent).toBe("0123 4567 8901");
        expect(b.textContent).toBe("2345 6789 0123");
        expect(a.style.whiteSpace).toBe("nowrap");
        expect((screen.getByTestId("away-check") as HTMLElement).style.paddingBottom).toBe("8px");
        for (const testId of ["away-matches", "away-no-match"]) expect((screen.getByTestId(testId) as HTMLElement).style.minHeight).toBe("24px");
        expect((screen.getByTestId("away-check-buttons") as HTMLElement).style.flexWrap).toBe("wrap");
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
        await waitFor(() => expect(matches).toBeEnabled(), { timeout: SETTLE_MS * 3 });
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000, false, { check_code: CODE, confirmed: true })] }));
        fireEvent.click(matches);
        await waitFor(() => expect(rpc.AwayConfirmCommand).toHaveBeenCalledWith({ tab: true }, { pairing_id: id, code: CODE }));
        await waitFor(() => expect(screen.queryByTestId("away-check")).not.toBeInTheDocument());
        expect(screen.getByTestId("away-paired")).toBeInTheDocument();
    });

    it("It doesn't match disconnects the pairing as a mismatch without confirming it, and says what it does", async () => {
        const id = "g".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000, false, { check_code: CODE })] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [] }));
        expect(await screen.findByTestId("away-check")).toHaveTextContent("the pairing is disconnected and you can pair again");
        fireEvent.click(await screen.findByTestId("away-no-match"));
        await waitFor(() => expect(rpc.AwayRevokeCommand).toHaveBeenCalledWith({ tab: true }, { pairing_id: id, mismatch: true }));
        expect(rpc.AwayConfirmCommand).not.toHaveBeenCalled();
        await waitFor(() => expect(screen.queryByTestId("away-check")).not.toBeInTheDocument());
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
        const matches = await screen.findByTestId("away-matches");
        await waitFor(() => expect(matches).toBeEnabled(), { timeout: SETTLE_MS * 3 });
        fireEvent.click(matches);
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

    it("turning the switch off clears the code, and keeps the paired browsers with Disconnect", async () => {
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing("c".repeat(32), 1_700_000_000_000)] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        fireEvent.click(await screen.findByTestId("away-pair"));
        expect(await screen.findByTestId("away-code")).toBeInTheDocument();
        expect(await screen.findByTestId("away-paired")).toBeInTheDocument();
        setSettings({});
        await waitFor(() => expect(screen.queryByTestId("away-code")).not.toBeInTheDocument());
        expect(screen.getByTestId("away-paired")).toBeInTheDocument();
        expect(screen.queryByTestId("away-check")).not.toBeInTheDocument();
        expect(screen.queryByTestId("away-pair")).not.toBeInTheDocument();
    });

    it("lists the paired browsers with the switch off, and Disconnect works there", async () => {
        const id = "o".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_700_000_000_000)] }));
        render(() => <AwayRows />);
        fireEvent.click(await screen.findByTestId("away-disconnect"));
        await waitFor(() => expect(rpc.AwayRevokeCommand).toHaveBeenCalledWith({ tab: true }, { pairing_id: id }));
    });

    it("drops an older list answer that arrives after the one read since a Disconnect", async () => {
        const id = "s".repeat(32);
        const still = { pairings: [pairing(id, 1_700_000_000_000, false, { confirmed: true })] };
        let release: (v: unknown) => void = () => {};
        rpc.AwayPairingsCommand.mockImplementationOnce(async () => still);
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        await screen.findByTestId("away-paired");
        // A slow read starts (the switch goes off and on), then the person disconnects and the read after that answers first.
        rpc.AwayPairingsCommand.mockImplementationOnce(() => new Promise((r) => (release = r)));
        setSettings({});
        fireEvent.click(screen.getByTestId("away-disconnect"));
        await waitFor(() => expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument());
        release(still);
        await new Promise((r) => setTimeout(r, 0));
        expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument();
    });

    it("says a Disconnect the cloud has not taken is not confirmed, and keeps Disconnect", async () => {
        rpc.AwayPairingsCommand.mockImplementation(async () => ({
            pairings: [{ ...pairing("e".repeat(32), 1_700_000_000_000), ended_here: true }],
        }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        expect(await screen.findByTestId("away-paired")).toHaveTextContent("Disconnecting, not confirmed: try again");
        expect(screen.getByTestId("away-disconnect")).toBeInTheDocument();
        expect(screen.queryByTestId("away-check")).not.toBeInTheDocument();
    });

    it("offers Allow viewing for a browser whose viewing was stopped, and reads the list again", async () => {
        const id = "f".repeat(32);
        const row = pairing(id, 1_700_000_000_000, false, { confirmed: true });
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [{ ...row, stopped_device: `away:${id}` }] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        const allow = await screen.findByTestId("away-allow-viewing");
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [row] }));
        fireEvent.click(allow);
        await waitFor(() => expect(rpc.ViewerStopWatchingCommand).toHaveBeenCalledWith({ tab: true }, { device_id: `away:${id}`, resume: true }));
        await waitFor(() => expect(screen.queryByTestId("away-allow-viewing")).not.toBeInTheDocument());
    });

    it("says the list could not be read, with the switch off too", async () => {
        rpc.AwayPairingsCommand.mockImplementation(async () => {
            throw new Error("UNAVAILABLE: sign in to AgentMux Cloud to use AgentMux Away");
        });
        render(() => <AwayRows />);
        const error = await screen.findByTestId("away-list-error");
        expect(error).toHaveTextContent("Could not read the list of paired browsers: sign in to AgentMux Cloud");
        expect(error).not.toHaveTextContent("UNAVAILABLE");
        // Read again with an answer: the message goes.
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [] }));
        setSettings({ "away:allow": true });
        await waitFor(() => expect(screen.queryByTestId("away-list-error")).not.toBeInTheDocument());
    });

    it("keeps a pairing stopped for safety listed, says why, and Dismiss clears it", async () => {
        const id = "q".repeat(32);
        const stopped = { ...pairing(id, 1_700_000_000_000, true), stopped_for_safety: true };
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [stopped] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        const row = await screen.findByTestId("away-paired");
        expect(row).toHaveTextContent("Stopped for safety: another key turned up");
        expect(row).not.toHaveTextContent("Disconnecting");
        expect(screen.queryByTestId("away-check")).not.toBeInTheDocument();
        const dismiss = screen.getByTestId("away-disconnect");
        expect(dismiss).toHaveTextContent("Dismiss");
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [] }));
        fireEvent.click(dismiss);
        await waitFor(() => expect(rpc.AwayRevokeCommand).toHaveBeenCalledWith({ tab: true }, { pairing_id: id, dismiss: true }));
        await waitFor(() => expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument());
    });

    it("keeps a pairing that was stopped for safety while its Disconnect was on the way", async () => {
        const id = "4".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1_000, false, { confirmed: true })] }));
        let answer: (v: unknown) => void = () => {};
        rpc.AwayRevokeCommand.mockImplementationOnce(() => new Promise((r) => (answer = r)));
        vi.useFakeTimers();
        try {
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await vi.advanceTimersByTimeAsync(0);
            fireEvent.click(screen.getByTestId("away-disconnect"));
            expect(rpc.AwayRevokeCommand).toHaveBeenCalledWith({ tab: true }, { pairing_id: id });
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [{ ...pairing(id, 1_000, true), stopped_for_safety: true }] }));
            await vi.advanceTimersByTimeAsync(WAITING_MS);
            expect(screen.getByTestId("away-paired")).toHaveTextContent("Stopped for safety");
            // The Disconnect is answered, and the list can't be read again: the row is still there to be read.
            rpc.AwayPairingsCommand.mockImplementation(async () => {
                throw new Error("UNAVAILABLE: AgentMux Cloud did not answer");
            });
            answer(undefined);
            await vi.advanceTimersByTimeAsync(0);
            expect(screen.getByTestId("away-list-error")).toBeInTheDocument();
            expect(screen.getByTestId("away-paired")).toHaveTextContent("Stopped for safety");
        } finally {
            vi.useRealTimers();
        }
    });

    it("shows a pairing stopped for safety next to the reason the list could not be read, and keeps the other rows", async () => {
        const [paired, stopped] = ["1".repeat(32), "2".repeat(32)];
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(paired, 2_000, false, { confirmed: true })], list_error: null }));
        vi.useFakeTimers();
        try {
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await vi.advanceTimersByTimeAsync(0);
            expect(screen.getAllByTestId("away-paired")).toHaveLength(1);
            rpc.AwayPairingsCommand.mockImplementation(async () => ({
                pairings: [{ ...pairing(stopped, 1_000, true), stopped_for_safety: true }],
                list_error: "UNAVAILABLE: AgentMux Cloud did not answer",
            }));
            await vi.advanceTimersByTimeAsync(WAITING_MS);
            const rows = screen.getAllByTestId("away-paired");
            expect(rows).toHaveLength(2);
            expect(rows[1]).toHaveTextContent("Stopped for safety");
            expect(screen.getByTestId("away-list-error")).toHaveTextContent("Could not read the list of paired browsers: AgentMux Cloud did not answer");
            // Read again: the message goes.
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(paired, 2_000, false, { confirmed: true })], list_error: null }));
            await vi.advanceTimersByTimeAsync(WAITING_MS);
            expect(screen.queryByTestId("away-list-error")).not.toBeInTheDocument();
        } finally {
            vi.useRealTimers();
        }
    });

    it("takes a dismissed pairing off the list although the list can't be read, and it stays gone", async () => {
        const stopped = { ...pairing("3".repeat(32), 1_000, true), stopped_for_safety: true };
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [stopped], list_error: "UNAVAILABLE: AgentMux Cloud did not answer" }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        const dismiss = await screen.findByTestId("away-disconnect");
        rpc.AwayPairingsCommand.mockImplementation(async () => {
            throw new Error("UNAVAILABLE: AgentMux Cloud did not answer");
        });
        fireEvent.click(dismiss);
        await waitFor(() => expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument());
        const n = rpc.AwayPairingsCommand.mock.calls.length;
        setSettings({});
        await waitFor(() => expect(rpc.AwayPairingsCommand.mock.calls.length).toBeGreaterThan(n));
        await waitFor(() => expect(screen.getByTestId("away-list-error")).toBeInTheDocument());
        expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument();
    });

    it("keeps Disconnect on a pairing stopped for safety that the cloud has not ended yet", async () => {
        const stopped = { ...pairing("r".repeat(32), 1_700_000_000_000), ended_here: true, stopped_for_safety: true };
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [stopped] }));
        setSettings({ "away:allow": true });
        render(() => <AwayRows />);
        expect(await screen.findByTestId("away-paired")).toHaveTextContent("Stopped for safety: another key turned up");
        expect(screen.getByTestId("away-disconnect")).toHaveTextContent("Disconnect");
    });

    it("says to pair again for a pairing that can't finish, and stops reading for it", async () => {
        const id = "t".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [{ ...pairing(id, 1_700_000_000_000), pair_again: true }] }));
        vi.useFakeTimers({ shouldAdvanceTime: true });
        try {
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            expect(await screen.findByTestId("away-pair-again")).toHaveTextContent("This pairing can't finish. Disconnect it and pair again.");
            expect(screen.queryByTestId("away-check")).not.toBeInTheDocument();
            expect(screen.getByTestId("away-disconnect")).toBeInTheDocument();
            const n = rpc.AwayPairingsCommand.mock.calls.length;
            await vi.advanceTimersByTimeAsync(WAITING_MS * 3);
            expect(rpc.AwayPairingsCommand.mock.calls.length).toBe(n);
        } finally {
            vi.useRealTimers();
        }
    });

    it("shows why the switch failed under it", async () => {
        rpc.SetConfigCommand.mockImplementationOnce(async () => {
            throw new Error("FORBIDDEN: only the person at this computer can change this");
        });
        render(() => <AwayRows />);
        fireEvent.click(screen.getByRole("switch", { name: "Allow AgentMux Away" }));
        expect(await screen.findByTestId("away-switch-error")).toHaveTextContent("only the person at this computer can change this");
    });

    it("keeps reading the list while a pairing waits for the browser's key and after its code shows, and stops once none is live", async () => {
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
            // Still live with its code showing: read again, so the browser ending it shows here. Then nothing is left to read for.
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [] }));
            await vi.advanceTimersByTimeAsync(10_000);
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(4);
            await vi.advanceTimersByTimeAsync(60_000);
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(4);
        } finally {
            vi.useRealTimers();
        }
    });

    it("keeps each row in its place while a check code shows, whatever order the list comes in", async () => {
        const [a, b] = ["a".repeat(32), "b".repeat(32)];
        const compared = () => pairing(b, 2_000, false, { check_code: CODE });
        const earlier = () => pairing(a, 1_000, false, { check_code: "9999 9999 9999 9999 9999 9999" });
        vi.useFakeTimers();
        try {
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [compared()] }));
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await vi.advanceTimersByTimeAsync(SETTLE_MS);
            const row = screen.getByTestId("away-paired");
            const matches = screen.getByTestId("away-matches");
            // An earlier pairing now comes first in the list, with a code of its own.
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [earlier(), compared()] }));
            await vi.advanceTimersByTimeAsync(WAITING_MS);
            expect(screen.getAllByTestId("away-paired")).toHaveLength(2);
            expect(screen.getAllByTestId("away-paired")[0]).toBe(row);
            expect(screen.getAllByTestId("away-matches")[0]).toBe(matches);
            await vi.advanceTimersByTimeAsync(SETTLE_MS);
            fireEvent.click(matches);
            expect(rpc.AwayConfirmCommand).toHaveBeenCalledWith({ tab: true }, { pairing_id: b, code: CODE });
        } finally {
            vi.useRealTimers();
        }
    });

    it("lets It matches be pressed only after a check code has been on screen for a second, and again after it changes", async () => {
        const id = "c".repeat(32);
        let shown = CODE;
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1, false, { check_code: shown })] }));
        vi.useFakeTimers();
        try {
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await vi.advanceTimersByTimeAsync(0);
            expect(screen.getByTestId("away-matches")).toBeDisabled();
            expect(screen.getByTestId("away-no-match")).toBeEnabled();
            await vi.advanceTimersByTimeAsync(SETTLE_MS - 100);
            expect(screen.getByTestId("away-matches")).toBeDisabled();
            await vi.advanceTimersByTimeAsync(100);
            expect(screen.getByTestId("away-matches")).toBeEnabled();
            shown = "9999 4567 8901 2345 6789 0123";
            await vi.advanceTimersByTimeAsync(WAITING_MS - SETTLE_MS);
            expect(screen.getByTestId("away-check-code")).toHaveTextContent(shown);
            expect(screen.getByTestId("away-matches")).toBeDisabled();
            await vi.advanceTimersByTimeAsync(SETTLE_MS);
            expect(screen.getByTestId("away-matches")).toBeEnabled();
        } finally {
            vi.useRealTimers();
        }
    });

    it("waits that second again when something above the check code comes or goes", async () => {
        const [id, other] = ["d".repeat(32), "e".repeat(32)];
        const compared = () => pairing(id, 1, false, { check_code: CODE });
        const paired = () => pairing(other, 2, false, { confirmed: true });
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [paired(), compared()] }));
        rpc.AwayOfferCommand.mockImplementationOnce(async () => ({ code: "ABCD-EFGH", expires_at: Date.now() + 20_000 }));
        const settles = async (what: string) => {
            expect(screen.getByTestId("away-matches"), what).toBeDisabled();
            await vi.advanceTimersByTimeAsync(SETTLE_MS);
            expect(screen.getByTestId("away-matches"), what).toBeEnabled();
        };
        vi.useFakeTimers();
        try {
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await vi.advanceTimersByTimeAsync(0);
            await settles("the code came");
            fireEvent.click(screen.getByTestId("away-pair"));
            await vi.advanceTimersByTimeAsync(0);
            await settles("a pairing code above it came");
            // Reads that change nothing leave it as it is.
            await vi.advanceTimersByTimeAsync(20_000 - SETTLE_MS - 1);
            expect(screen.getByTestId("away-matches")).toBeEnabled();
            await vi.advanceTimersByTimeAsync(1);
            expect(screen.queryByTestId("away-code")).not.toBeInTheDocument();
            await settles("the pairing code's time was up");
            rpc.AwayPairingsCommand.mockImplementation(async () => {
                throw new Error("UNAVAILABLE: AgentMux Cloud did not answer");
            });
            await vi.advanceTimersByTimeAsync(WAITING_MS - SETTLE_MS);
            expect(screen.getByTestId("away-list-error")).toBeInTheDocument();
            await settles("the list's error came");
            // The error goes, and the row above gets a line of its own.
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [paired(), compared()] }));
            await vi.advanceTimersByTimeAsync(WAITING_MS - SETTLE_MS);
            expect(screen.queryByTestId("away-list-error")).not.toBeInTheDocument();
            await settles("the list's error went");
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [{ ...paired(), stopped_device: `away:${other}` }, compared()] }));
            await vi.advanceTimersByTimeAsync(WAITING_MS - SETTLE_MS);
            expect(screen.getByTestId("away-allow-viewing")).toBeInTheDocument();
            await settles("the row above got another line");
            rpc.AwayOfferCommand.mockImplementationOnce(async () => {
                throw new Error("UNAVAILABLE: too many codes just now. Wait a few minutes");
            });
            fireEvent.click(screen.getByTestId("away-pair"));
            await vi.advanceTimersByTimeAsync(0);
            expect(screen.getByTestId("away-error")).toBeInTheDocument();
            await settles("an error came");
        } finally {
            vi.useRealTimers();
        }
    });

    it("reads the list at once when a new code is made, so an earlier unfinished pairing stops asking to be compared", async () => {
        const id = "f".repeat(32);
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [pairing(id, 1, false, { check_code: CODE })] }));
        vi.useFakeTimers();
        try {
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await vi.advanceTimersByTimeAsync(0);
            expect(screen.getByTestId("away-check")).toBeInTheDocument();
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [{ ...pairing(id, 1), ended_here: true }] }));
            fireEvent.click(screen.getByTestId("away-pair"));
            await vi.advanceTimersByTimeAsync(0);
            expect(screen.getByTestId("away-code")).toBeInTheDocument();
            expect(screen.queryByTestId("away-check")).not.toBeInTheDocument();
        } finally {
            vi.useRealTimers();
        }
    });

    it("reads the list twice more for a disconnected pairing that is still listed, and no more than that", async () => {
        const id = "e".repeat(32);
        const paired = () => pairing(id, 1, false, { confirmed: true });
        rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [paired()] }));
        vi.useFakeTimers();
        try {
            setSettings({ "away:allow": true });
            render(() => <AwayRows />);
            await vi.advanceTimersByTimeAsync(0);
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [{ ...paired(), ended_here: true }] }));
            fireEvent.click(screen.getByTestId("away-disconnect"));
            await vi.advanceTimersByTimeAsync(0);
            expect(screen.getByTestId("away-paired")).toHaveTextContent("Disconnecting, not confirmed: try again");
            const after = rpc.AwayPairingsCommand.mock.calls.length;
            await vi.advanceTimersByTimeAsync(WAITING_MS * 6);
            expect(rpc.AwayPairingsCommand.mock.calls.length).toBe(after + 2);
            // Disconnect again: the list has caught up by the next read, and the row goes by itself.
            fireEvent.click(screen.getByTestId("away-disconnect"));
            await vi.advanceTimersByTimeAsync(0);
            rpc.AwayPairingsCommand.mockImplementation(async () => ({ pairings: [] }));
            await vi.advanceTimersByTimeAsync(WAITING_MS);
            expect(screen.queryByTestId("away-paired")).not.toBeInTheDocument();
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
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(1);
            setSettings({});
            // One read as it goes off: the paired browsers stay listed, to be disconnected. None after that.
            await vi.advanceTimersByTimeAsync(0);
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(2);
            await vi.advanceTimersByTimeAsync(60_000);
            expect(rpc.AwayPairingsCommand).toHaveBeenCalledTimes(2);
        } finally {
            vi.useRealTimers();
        }
    });
});
