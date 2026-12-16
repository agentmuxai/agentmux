// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status read (`block.GetControllerStatus`) the Swarm model makes when its tracked blocks change: one per block
 * it did not have before, not one per tracked block. The events it subscribes to keep the others' statuses.
 */

import * as mos from "@/store/mos";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({ tracked: vi.fn() }));

vi.mock("@/app/store/mps", () => ({
    muxEventSubscribe: vi.fn(() => () => {}),
    onMuxEvent: vi.fn(() => () => {}),
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: new Proxy(
        {},
        { get: (_t, name) => (name === "AgentTrackedBlocksCommand" ? rpc.tracked : async () => ({})) }
    ),
}));

const callSpy = vi.spyOn(mos, "callBackendService").mockImplementation(async () => []);

import { SwarmViewModel } from "./swarm-model";

const statusReads = () => callSpy.mock.calls.filter((c) => c[0] === "block" && c[1] === "GetControllerStatus").map((c) => (c[2] as string[])[0]);

describe("what the Swarm reads when the tracked blocks change", () => {
    let vm: SwarmViewModel;

    beforeEach(async () => {
        vi.useFakeTimers();
        rpc.tracked.mockReset().mockResolvedValue({ block_ids: [] });
        callSpy.mockClear();
        vm = new SwarmViewModel("block-1");
        await vi.advanceTimersByTimeAsync(0);
    });

    afterEach(() => {
        vm.dispose();
        vi.useRealTimers();
    });

    const track = async (ids: string[]) => {
        rpc.tracked.mockResolvedValue({ block_ids: ids });
        callSpy.mockClear();
        await vm.loadTrackedBlocks();
    };

    it("reads the status of each block it starts to track", async () => {
        await track(["b1", "b2", "b3"]);
        expect(statusReads().sort()).toEqual(["b1", "b2", "b3"]);
    });

    it("reads only the new block when one is added, and none when one goes", async () => {
        await track(["b1", "b2", "b3"]);
        await track(["b1", "b2", "b3", "b4"]);
        expect(statusReads()).toEqual(["b4"]);
        await track(["b1", "b3", "b4"]);
        expect(statusReads()).toEqual([]);
    });

    it("reads nothing when the same blocks are listed again", async () => {
        await track(["b1", "b2"]);
        await track(["b2", "b1"]);
        expect(statusReads()).toEqual([]);
    });

    it("reads a block again that went and came back", async () => {
        await track(["b1", "b2"]);
        await track(["b1"]);
        await track(["b1", "b2"]);
        expect(statusReads()).toEqual(["b2"]);
    });
});
