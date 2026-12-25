// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The linked text of a message reads the list of agents and follows it in the same computation, so a redraw of the
 * only follower loads the list again. An unchanged list must not redraw it, or it loads for ever.
 */

import { createRenderEffect, createRoot } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

const srv = vi.hoisted(() => ({
    agents: [] as Array<Record<string, unknown>>,
    loads: 0,
    changed: new Set<() => void>(),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        // A new copy each time, as over RPC. Every load also moves a time and the order, as a busy agent does.
        ListAgentDefinitionsCommand: async () => {
            srv.loads++;
            // Stops a looping store, so a failure ends instead of hanging.
            if (srv.loads > 20) return new Promise(() => {});
            const agents = srv.agents.map((a) => ({ ...a, updated_at: srv.loads }));
            return srv.loads % 2 ? agents : agents.reverse();
        },
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({
    onMuxEvent: (_event: string, handler: () => void) => {
        srv.changed.add(handler);
        return () => srv.changed.delete(handler);
    },
}));
vi.mock("@/app/store/ws", () => ({ addWSReconnectHandler: () => {} }));

const flush = async () => {
    for (let i = 0; i < 200; i++) await Promise.resolve();
};

/** A message's text as it is drawn: the only thing on screen that names agents. */
async function soleMessage() {
    const { agentRoster, followAgentNames } = await import("./agent-names");
    const drawn: string[] = [];
    let dispose = () => {};
    createRoot((d) => {
        dispose = d;
        createRenderEffect(() => {
            followAgentNames();
            drawn.push(
                agentRoster()
                    .map((a) => a.name)
                    .sort()
                    .join(",")
            );
        });
    });
    await flush();
    return { drawn, dispose };
}

describe("a message that is the only follower of the agent list", () => {
    beforeEach(() => {
        vi.resetModules();
        srv.loads = 0;
        srv.changed.clear();
        srv.agents = [];
    });

    it("loads an empty list once and rests", async () => {
        const { drawn, dispose } = await soleMessage();
        expect(srv.loads).toBe(1);
        expect(drawn).toEqual([""]);
        dispose();
    });

    it("rests after one more load when only other fields and the order change between loads", async () => {
        srv.agents = [
            { id: "def-1", slug: "tess-2", name: "Tess" },
            { id: "def-2", slug: "bo", name: "Bo" },
        ];
        const { drawn, dispose } = await soleMessage();
        expect(srv.loads).toBe(2);
        expect(drawn).toEqual(["", "Bo,Tess"]);
        dispose();
    });

    it("still redraws when an agent is renamed", async () => {
        srv.agents = [{ id: "def-1", slug: "tess-2", name: "Tess" }];
        const { drawn, dispose } = await soleMessage();
        srv.agents = [{ id: "def-1", slug: "tess-2", name: "Tess the second" }];
        srv.changed.forEach((handler) => handler());
        await new Promise((resolve) => setTimeout(resolve, 250));
        await flush();
        expect(drawn.at(-1)).toBe("Tess the second");
        expect(srv.loads).toBeLessThanOrEqual(4);
        dispose();
    });
});
