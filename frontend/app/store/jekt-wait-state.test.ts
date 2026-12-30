// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const sync = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { JektWaitingSyncCommand: (...a: unknown[]) => sync(...a) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn() }));

import { __resetJektWaitState, ledByLeader, noteJektWait, putAwayRaised, raisedToPerson, syncJektWait, waitingForLeader } from "./jekt-wait-state";

const view = (block_id: string, over: Partial<Parameters<typeof noteJektWait>[0]> = {}) => ({ block_id, led: [], waiting: 0, lead: "", raised: [], collided: [], failed: [], ...over });

beforeEach(() => {
    sync.mockReset();
});
afterEach(() => __resetJektWaitState());

describe("jekt-wait-state sync", () => {
    it("learns how the panes stand from srv when the window opens", async () => {
        sync.mockResolvedValue({ panes: [view("p1", { led: ["m1"], waiting: 1, lead: "AgentY" }), view("p2", { raised: ["m2"] })] });
        await syncJektWait();
        expect(sync).toHaveBeenCalledWith({}, { block_id: "", seen: [] });
        expect(ledByLeader("p1").has("m1")).toBe(true);
        expect(waitingForLeader("p1")).toEqual({ count: 1, lead: "AgentY" });
        expect(raisedToPerson("p2").has("m2")).toBe(true);
    });

    it("keeps what an event said over a snapshot that was asked for earlier", async () => {
        let answer: (v: unknown) => void = () => {};
        sync.mockReturnValue(new Promise((resolve) => (answer = resolve)));
        const asked = syncJektWait();
        noteJektWait(view("p1", { raised: ["m1"] }));
        answer({ panes: [view("p1", { led: ["m1"], waiting: 1, lead: "AgentY" })] });
        await asked;
        expect(ledByLeader("p1").has("m1")).toBe(false);
        expect(raisedToPerson("p1").has("m1")).toBe(true);
    });

    it("takes a snapshot asked for after the last event, so a missed event is learned", async () => {
        noteJektWait(view("p1", { led: ["m1"], waiting: 1, lead: "AgentY" }));
        sync.mockResolvedValue({ panes: [view("p1", { raised: ["m1"] })] });
        await syncJektWait("p1");
        expect(raisedToPerson("p1").has("m1")).toBe(true);
    });

    it("leaves the state as it was when srv does not answer", async () => {
        sync.mockRejectedValue(new Error("no srv"));
        noteJektWait(view("p1", { raised: ["m1"] }));
        await syncJektWait();
        expect(raisedToPerson("p1").has("m1")).toBe(true);
    });

    it("puts away only the messages srv passed to the person, and takes srv's answer as the last word", async () => {
        noteJektWait(view("p1", { raised: ["m1"], led: ["m3"], waiting: 1, lead: "AgentY" }));
        sync.mockResolvedValue({ panes: [view("p1", { led: ["m3"], waiting: 1, lead: "AgentY" })] });
        putAwayRaised("p1", ["m1", "m3", "other"]);
        expect(sync).toHaveBeenCalledWith({}, { block_id: "p1", seen: ["m1"] });
        await Promise.resolve();
        await Promise.resolve();
        expect(raisedToPerson("p1").has("m1")).toBe(false);
        putAwayRaised("p1", ["nothing"]);
        expect(sync).toHaveBeenCalledTimes(1);
    });
});
