// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** `clearLaunchBlocked`: a mark left behind reads as signed out until a process runs, so a failed write is tried again. */

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    meta: {} as Record<string, unknown>,
    setMeta: vi.fn(),
}));

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { SetMetaCommand: (...a: unknown[]) => h.setMeta(...a) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mos", () => ({
    getMuxObjectAtom: () => () => ({ meta: h.meta }),
    makeORef: (type: string, id: string) => `${type}:${id}`,
}));

import { clearLaunchBlocked } from "./launch-blocked";

const clearing = [
    expect.anything(),
    { oref: "block:blk", meta: { "agent:launch_blocked": null, "agent:launch_blocked_at_ms": null } },
];

describe("clearLaunchBlocked", () => {
    beforeEach(() => {
        h.meta = { "agent:launch_blocked": "sign_in" };
        h.setMeta.mockReset().mockResolvedValue(undefined);
    });

    it("writes once when the write lands, and not at all without a mark", async () => {
        await clearLaunchBlocked("blk");
        expect(h.setMeta.mock.calls).toEqual([clearing]);
        h.meta = {};
        await clearLaunchBlocked("blk");
        expect(h.setMeta).toHaveBeenCalledTimes(1);
    });

    it("tries a failed write once more", async () => {
        h.setMeta.mockRejectedValueOnce(new Error("write failed"));
        await clearLaunchBlocked("blk");
        expect(h.setMeta.mock.calls).toEqual([clearing, clearing]);
    });

    it("gives up after the second failure without throwing: the launch goes on", async () => {
        h.setMeta.mockRejectedValue(new Error("write failed"));
        await expect(clearLaunchBlocked("blk")).resolves.toBeUndefined();
        expect(h.setMeta).toHaveBeenCalledTimes(2);
    });
});
