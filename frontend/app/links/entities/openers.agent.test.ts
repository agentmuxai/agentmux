// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A link to an agent names it by its uid, its name or its id (the slug messages and tasks use): the agent meant is
// the one that is shown or opened, and what can't be settled here goes to srv as written, which says why.

import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    rows: [] as string[],
    defs: [] as { id: string; name: string; slug: string; is_seeded: number }[],
    defsFail: false,
    go: vi.fn<(agent: { agent_id: string; name: string }) => Promise<void>>(async () => {}),
}));
vi.mock("@/app/store/trail-hooks", () => ({ asGesture: (run: () => Promise<void>) => run() }));
vi.mock("@/app/store/misc-utils", () => ({ getHostName: () => "Here" }));
vi.mock("@/app/store/agent-runtime-live", () => ({
    sharedAgentRuntime: () => ({ rowOf: (id: string) => (h.rows.includes(id) ? { agent_id: id } : undefined) }),
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListAgentDefinitionsCommand: async () => {
            if (h.defsFail) throw new Error("no srv");
            return h.defs;
        },
    },
}));
vi.mock("@/app/modals/palette-agents", () => ({ goToAgent: h.go }));

import { openAgentEntity } from "./openers";

const link = (id: string) => openAgentEntity({ kind: "agent", id, name: id });

beforeEach(() => {
    h.rows = [];
    h.defs = [
        { id: "uid-0", name: "Claude", slug: "claude", is_seeded: 1 },
        { id: "uid-1", name: "Name #2", slug: "name-2", is_seeded: 0 },
        { id: "uid-2", name: "Ada", slug: "dora", is_seeded: 0 },
        { id: "uid-3", name: "Dora", slug: "dora-old", is_seeded: 0 },
        { id: "uid-4", name: "Bo", slug: "twin", is_seeded: 0 },
        { id: "uid-5", name: "Cy", slug: "twin", is_seeded: 0 },
        { id: "uid-6", name: "Éva", slug: "va", is_seeded: 0 },
        { id: "uid-7", name: "éva", slug: "va-2", is_seeded: 0 },
    ];
    h.defsFail = false;
    h.go.mockClear();
});

describe("a link to an agent", () => {
    it.each([
        ["its id", "name-2", { agent_id: "uid-1", name: "Name #2" }],
        ["its id in other letter case", "NAME-2", { agent_id: "uid-1", name: "Name #2" }],
        ["its name", "name #2", { agent_id: "uid-1", name: "Name #2" }],
        ["a name that is another agent's id too", "dora", { agent_id: "uid-3", name: "Dora" }],
        ["a name that differs from another only in an accented letter's case", "éva", { agent_id: "uid-7", name: "éva" }],
    ])("goes to the agent by %s", async (_how, id, agent) => {
        expect(await link(id)).toEqual({ ok: true });
        expect(h.go).toHaveBeenCalledWith(agent);
    });

    it.each([
        ["an id two agents share", "twin"],
        ["a template", "claude"],
        ["a name nobody here has", "wilma"],
    ])("leaves %s to srv, which says why it doesn't open", async (_what, id) => {
        await link(id);
        expect(h.go).toHaveBeenCalledWith({ agent_id: id, name: id });
    });

    it("asks nothing about an agent the window knows, and goes on when srv can't list them", async () => {
        h.rows = ["uid-9"];
        h.defsFail = true;
        await openAgentEntity({ kind: "agent", id: "uid-9", name: "Nine" });
        expect(h.go).toHaveBeenCalledWith({ agent_id: "uid-9", name: "Nine" });
        await link("name-2");
        expect(h.go).toHaveBeenLastCalledWith({ agent_id: "name-2", name: "name-2" });
    });

    it("says which computer an agent of another one runs on", async () => {
        const answer = await openAgentEntity({ kind: "agent", id: "wilma", name: "Wilma", computer: "attic" });
        expect(answer).toEqual({ ok: false, reason: "Wilma runs on attic" });
        expect(h.go).not.toHaveBeenCalled();
        await openAgentEntity({ kind: "agent", id: "uid-1", name: "Name #2", computer: "here" });
        expect(h.go).toHaveBeenCalledWith({ agent_id: "uid-1", name: "Name #2" });
    });
});
