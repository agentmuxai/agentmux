// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// srv starts the file manager, and Windows keeps a window opened that way behind the app unless the app, which is
// in front at the click, says it may come forward.

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ calls: [] as string[], api: {} as { allowForeground?: () => Promise<void> } }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        FsRevealCommand: async (_c: unknown, req: { path: string }) => void h.calls.push(`reveal ${req.path}`),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/util/app-api", () => ({ getApi: () => h.api }));

import { revealInOs } from "./files-open";

describe("showing a path in the file manager", () => {
    beforeEach(() => {
        h.calls.length = 0;
    });

    it("lets its window come forward before srv opens it", async () => {
        h.api = { allowForeground: async () => void h.calls.push("allow") };
        await revealInOs("/a/b.txt");
        expect(h.calls).toEqual(["allow", "reveal /a/b.txt"]);
    });

    it("opens it all the same when the host refuses or has no such call", async () => {
        h.api = { allowForeground: () => Promise.reject(new Error("unknown command")) };
        await revealInOs("/a/b.txt");
        h.api = {};
        await revealInOs("/a/c.txt");
        expect(h.calls).toEqual(["reveal /a/b.txt", "reveal /a/c.txt"]);
    });
});
