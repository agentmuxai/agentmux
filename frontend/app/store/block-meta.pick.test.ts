// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane's colour and backdrop show at the pick and are saved behind it (`pickBlockMeta`). Run against the real object
 * store: srv's answer comes before the update that carries the change, and answers to quick picks come late.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    saves: [] as { done: () => void; fail: (e: Error) => void }[],
    stored: {} as Record<string, unknown>,
    said: vi.fn(),
}));

vi.mock("@/app/store/mps", () => ({ muxEventSubscribe: () => () => {} }));
vi.mock("@/app/store/mps-events", () => ({ WpsEvent: { MuxObjUpdate: "waveobj:update" } }));
vi.mock("@/util/endpoints", () => ({
    getWebServerEndpoint: () => "http://127.0.0.1:1",
    isWebServerEndpointSet: () => true,
}));
// GetObject answers with whatever is stored now.
vi.mock("@/util/fetchutil", () => ({ fetch: () => Promise.resolve({ ok: true, json: () => Promise.resolve({ data: h.stored }) }) }));
vi.mock("@/util/app-api", () => ({ getApi: () => ({ getAuthKey: () => "k" }) }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { SetMetaCommand: () => new Promise<void>((done, fail) => h.saves.push({ done, fail })) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/notification/action-failed", () => ({ sayActionFailed: h.said }));

const block = (version: number, color: string) => ({ otype: "block", oid: "b1", version, meta: { view: "agent", "frame:color": color } }) as any;
const settle = () => new Promise((r) => setTimeout(r, 0));

async function open() {
    const MOS = await import("./mos");
    const { pickBlockMeta } = await import("./block-meta");
    /** srv stored it, and its update reached the window. */
    const update = (version: number, color: string) => {
        h.stored = block(version, color);
        MOS.updateMuxObject({ updatetype: "update", otype: "block", oid: "b1", obj: h.stored } as any);
    };
    update(1, "teal");
    const shown = () => MOS.getObjectValue<Block>("block:b1")?.meta?.["frame:color"];
    return { update, shown, pick: (color: string) => void pickBlockMeta("b1", { "frame:color": color } as never) };
}

describe("pickBlockMeta", () => {
    beforeEach(() => {
        vi.resetModules();
        h.saves.length = 0;
        h.said.mockClear();
    });

    it("shows the last pick at once, and a late answer to an earlier one never brings its colour back", async () => {
        const { update, shown, pick } = await open();

        pick("rose");
        expect(shown()).toBe("rose");
        pick("amber");
        expect(shown()).toBe("amber");

        update(2, "rose");
        h.saves[0].done();
        await settle();
        expect(shown()).toBe("amber");

        // The answer to amber arrives before the update that carries it.
        h.stored = block(3, "amber");
        h.saves[1].done();
        expect(shown()).toBe("amber");
        await settle();
        expect(shown()).toBe("amber");

        // Nothing is held any more: another agent's change shows.
        update(4, "green");
        expect(shown()).toBe("green");
        expect(h.said).not.toHaveBeenCalled();
    });

    it("goes back to what is stored and says so when the save fails, but not for a pick already replaced", async () => {
        const { shown, pick } = await open();

        pick("rose");
        pick("amber");
        h.saves[0].fail(new Error("no answer"));
        await settle();
        expect(shown()).toBe("amber");
        expect(h.said).not.toHaveBeenCalled();

        h.saves[1].fail(new Error("no answer"));
        await settle();
        expect(shown()).toBe("teal");
        expect(h.said).toHaveBeenCalledTimes(1);
    });
});
