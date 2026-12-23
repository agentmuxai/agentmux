// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A copy or move that ended while the app was disconnected sent its last event to nobody.

import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    reconnect: [] as (() => void)[],
    running: vi.fn(async (_c: unknown, _req: { op_ids: string[] }) => ({ running: [] as string[] })),
    next: 0,
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        FsOpStartCommand: async () => ({ op_id: `op${++h.next}` }),
        FsOpRunningCommand: h.running,
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/domain-store", () => ({
    onReconnectRefresh: (fn: () => void) => {
        h.reconnect.push(fn);
        return () => void h.reconnect.splice(h.reconnect.indexOf(fn), 1);
    },
}));

import { FilesOps, opFinishedText, type OpView } from "./files-ops";

const reconnect = async () => {
    for (const fn of h.reconnect) fn();
    for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

describe("file jobs after the app reconnects", () => {
    it("drops the one srv no longer runs, says so, and keeps the one still running", async () => {
        const ops = new FilesOps("block-1");
        const finished: OpView[] = [];
        ops.onFinished = (op) => finished.push(op);
        await ops.start("move", ["/a/report.pdf"], "/b");
        await ops.start("copy", ["/a/notes.md"], "/b");
        h.running.mockResolvedValueOnce({ running: ["op2"] });

        await reconnect();

        expect(h.running).toHaveBeenLastCalledWith({}, { op_ids: ["op1", "op2"] });
        expect(ops.ops().map((o) => o.op_id)).toEqual(["op2"]);
        expect(finished.map((o) => o.op_id)).toEqual(["op1"]);
        expect(opFinishedText(finished[0])).toEqual({ text: "The move of report.pdf ended while the app was reconnecting: check the folder", tone: "info" });
        ops.dispose();
        expect(h.reconnect).toEqual([]);
    });

    it("leaves every job when srv can't be asked", async () => {
        const ops = new FilesOps("block-2");
        await ops.start("copy", ["/a/notes.md"], "/b");
        h.running.mockRejectedValueOnce(new Error("timeout"));
        await reconnect();
        expect(ops.ops()).toHaveLength(1);
        ops.dispose();
    });
});
