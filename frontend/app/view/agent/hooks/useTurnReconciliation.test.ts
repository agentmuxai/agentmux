// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createRoot, createSignal } from "solid-js";
import { createStore } from "solid-js/store";
import { afterEach, describe, expect, it, vi } from "vitest";
import { recycleBlockers } from "@/app/store/recycle-blockers";
import { DEFERRED_REFRESH_REPOLL_MS, useFocusRepoll, useHeldMessageDelivery } from "./useTurnReconciliation";

const flush = () => new Promise((r) => setTimeout(r, 0));

describe("useFocusRepoll", () => {
    function mount(status: { turn_active?: boolean } | null | Error) {
        const [focused, setFocused] = createSignal(true);
        const track = vi.fn();
        const flushRefresh = vi.fn();
        const getStatus = vi.fn(async () => {
            if (status instanceof Error) throw status;
            return status;
        });
        const dispose = createRoot((d) => {
            useFocusRepoll({
                blockId: "b1",
                windowFocused: focused,
                trackTurnJustEnded: track,
                flushPendingControllerRefresh: flushRefresh,
                getControllerStatus: getStatus,
            });
            return d;
        });
        return { setFocused, track, flushRefresh, getStatus, dispose };
    }

    it("doesn't poll at mount (the one-shot covers that)", async () => {
        const m = mount({ turn_active: false });
        await flush();
        expect(m.getStatus).not.toHaveBeenCalled();
        m.dispose();
    });

    it("on refocus, feeds the reading to the edge detector and flushes on confirmed idle", async () => {
        const m = mount({ turn_active: false });
        m.setFocused(false);
        m.setFocused(true);
        await flush();
        expect(m.track).toHaveBeenCalledWith(false);
        expect(m.flushRefresh).toHaveBeenCalledTimes(1);
        m.dispose();
    });

    it("doesn't flush while the backend reports an active turn", async () => {
        const m = mount({ turn_active: true });
        m.setFocused(false);
        m.setFocused(true);
        await flush();
        expect(m.track).toHaveBeenCalledWith(true);
        expect(m.flushRefresh).not.toHaveBeenCalled();
        m.dispose();
    });

    it("ignores a missing status and a failed RPC", async () => {
        for (const status of [null, new Error("down")]) {
            const m = mount(status);
            m.setFocused(false);
            m.setFocused(true);
            await flush();
            expect(m.track).not.toHaveBeenCalled();
            expect(m.flushRefresh).not.toHaveBeenCalled();
            m.dispose();
        }
    });
});

describe("useHeldMessageDelivery", () => {
    function mount(held: boolean) {
        const [state, setState] = createStore<{ currentTool: string | null; turnPhase: { kind: string } }>({
            currentTool: null,
            turnPhase: { kind: "Streaming" },
        });
        const flushHeld = vi.fn();
        const flushRefresh = vi.fn();
        const dispose = createRoot((d) => {
            useHeldMessageDelivery({
                paneModel: { state } as never,
                hasHeldMessages: () => held,
                flushHeldMessages: flushHeld,
                flushPendingControllerRefresh: flushRefresh,
            });
            return d;
        });
        return { setState, flushHeld, flushRefresh, dispose };
    }

    it("delivers held messages at the next tool-call boundary", () => {
        const m = mount(true);
        m.setState("currentTool", "Bash");
        expect(m.flushHeld).toHaveBeenCalledTimes(1);
        m.setState("currentTool", "Bash"); // same tool: not a new boundary
        expect(m.flushHeld).toHaveBeenCalledTimes(1);
        m.dispose();
    });

    it("falls back to turn end, and runs the deferred refresh there even with nothing held", () => {
        const held = mount(true);
        held.setState("turnPhase", { kind: "Done" });
        expect(held.flushHeld).toHaveBeenCalled();
        expect(held.flushRefresh).toHaveBeenCalled();
        held.dispose();

        const none = mount(false);
        none.setState("turnPhase", { kind: "Idle" });
        expect(none.flushHeld).not.toHaveBeenCalled();
        expect(none.flushRefresh).toHaveBeenCalled();
        none.dispose();
    });

    it("does nothing mid-turn with nothing held", () => {
        const m = mount(false);
        m.setState("currentTool", "Read");
        expect(m.flushHeld).not.toHaveBeenCalled();
        expect(m.flushRefresh).not.toHaveBeenCalled();
        m.dispose();
    });

    it("a held message blocks a renderer recycle while the pane is mounted", () => {
        const m = mount(true);
        expect(recycleBlockers()).toContain("a message is waiting to be sent");
        m.dispose();
        expect(recycleBlockers()).not.toContain("a message is waiting to be sent");
    });
});

describe("a deferred refresh that waits to hear the turn ended", () => {
    afterEach(() => vi.useRealTimers());

    function mount() {
        vi.useFakeTimers();
        const state = { awaiting: true, active: false };
        const track = vi.fn();
        const flushRefresh = vi.fn();
        const getStatus = vi.fn(async () => ({ turn_active: state.active }));
        const dispose = createRoot((d) => {
            useFocusRepoll({
                blockId: "b1",
                windowFocused: () => true,
                trackTurnJustEnded: track,
                flushPendingControllerRefresh: flushRefresh,
                awaitingIdleForRefresh: () => state.awaiting,
                getControllerStatus: getStatus,
            });
            return d;
        });
        const ask = (times: number) => vi.advanceTimersByTimeAsync(times * DEFERRED_REFRESH_REPOLL_MS);
        return { state, track, flushRefresh, getStatus, ask, dispose };
    }

    it("asks the backend without any refocus, and acts on the second idle answer in a row", async () => {
        const m = mount();
        await m.ask(1);
        expect(m.getStatus).toHaveBeenCalledTimes(1);
        expect(m.track).not.toHaveBeenCalled();
        expect(m.flushRefresh).not.toHaveBeenCalled();
        await m.ask(1);
        expect(m.track).toHaveBeenCalledWith(false);
        expect(m.flushRefresh).toHaveBeenCalledTimes(1);
        m.dispose();
    });

    it("starts over after an answer that says a turn is running", async () => {
        const m = mount();
        await m.ask(1);
        m.state.active = true;
        await m.ask(1);
        m.state.active = false;
        await m.ask(1);
        expect(m.flushRefresh).not.toHaveBeenCalled();
        await m.ask(1);
        expect(m.flushRefresh).toHaveBeenCalledTimes(1);
        m.dispose();
    });

    it("asks nothing when no refresh is waiting, or after the pane has gone", async () => {
        const m = mount();
        m.state.awaiting = false;
        await m.ask(3);
        expect(m.getStatus).not.toHaveBeenCalled();
        m.state.awaiting = true;
        m.dispose();
        await m.ask(3);
        expect(m.getStatus).not.toHaveBeenCalled();
    });
});
