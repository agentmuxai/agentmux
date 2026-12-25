// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** After a reconnect the Swarm reads its lists again: an event sent while the socket was down is gone. */

import * as mos from "@/store/mos";
import { describe, expect, it, vi } from "vitest";

const reconnect = vi.hoisted(() => ({ handlers: new Set<() => void>() }));
const rpc = vi.hoisted(() => ({
    tracked: vi.fn(async () => ({ block_ids: ["b1"] })),
    background: vi.fn(async () => ({ tasks: [] })),
    status: vi.fn(),
}));

vi.mock("@/app/store/domain-store", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/domain-store")>()),
    onReconnectRefresh: (refresh: () => void) => {
        reconnect.handlers.add(refresh);
        return () => void reconnect.handlers.delete(refresh);
    },
}));
vi.mock("@/app/store/mps", () => ({ muxEventSubscribe: () => () => {}, onMuxEvent: () => () => {} }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: new Proxy(
        {},
        {
            get: (_t, name) => {
                if (name === "AgentTrackedBlocksCommand") return rpc.tracked;
                if (name === "ListBackgroundTasksCommand") return rpc.background;
                return async () => ({});
            },
        }
    ),
}));

const service = vi.spyOn(mos, "callBackendService").mockImplementation(async (_s: string, method: string) => {
    if (method === "GetControllerStatus") rpc.status();
    return [];
});

import { SwarmViewModel } from "./swarm-model";

const listed = () => service.mock.calls.filter((call) => call[1] === "ListActive").length;

describe("the Swarm after a reconnect", () => {
    it("reads its lists and each block's state again, until disposed", async () => {
        const model = new SwarmViewModel("swarm-1");
        await vi.waitFor(() => expect(rpc.status).toHaveBeenCalled());
        const lists = listed();
        const background = rpc.background.mock.calls.length;
        const statuses = rpc.status.mock.calls.length;

        reconnect.handlers.forEach((handler) => handler());

        await vi.waitFor(() => expect(listed()).toBeGreaterThan(lists));
        await vi.waitFor(() => expect(rpc.background.mock.calls.length).toBeGreaterThan(background));
        await vi.waitFor(() => expect(rpc.status.mock.calls.length).toBeGreaterThan(statuses));

        model.dispose();
        expect(reconnect.handlers.size).toBe(0);
    });
});
