// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Who sees the first start (a new install, or a person who asked; never an upgrade), and the foreman it makes. */

import { beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    create: vi.fn(),
    seat: vi.fn(),
    remove: vi.fn(),
    content: new Map<string, string>(),
    write: vi.fn(),
}));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentDefCreateFromTemplateCommand: (_c: unknown, d: { template_id: string; name: string }) => rpc.create(d),
        AgentSetSeatCommand: (_c: unknown, d: unknown) => rpc.seat(d),
        DeleteAgentDefinitionCommand: (_c: unknown, d: unknown) => rpc.remove(d),
        GetAgentContentCommand: async (_c: unknown, d: { agent_id: string; content_type: string }) => {
            const content = rpc.content.get(`${d.agent_id} ${d.content_type}`);
            return content ? { content } : null;
        },
        SetAgentContentCommand: async (_c: unknown, d: { agent_id: string; content_type: string; content: string }) => {
            rpc.write(d);
            rpc.content.set(`${d.agent_id} ${d.content_type}`, d.content);
        },
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import type { AgentDefinition } from "@/app/store/rpc-api";

import { foremanFor, type MadeForeman, wantsFirstStart } from "./first-start";

const def = (over: Partial<AgentDefinition>) => ({ id: "x", provider: "claude", is_seeded: 0, ...over }) as AgentDefinition;
const template = def({ id: "tpl", is_seeded: 1 });
const own = def({ id: "mine" });
const foreman = def({ id: "f", seat: { role: "foreman" } as AgentDefinition["seat"] });

describe("wantsFirstStart", () => {
    it("shows on a new install with only templates", () => {
        expect(wantsFirstStart("pending", [template], false)).toBe(true);
    });

    it("never shows on its own to an upgrade, which has no state", () => {
        expect(wantsFirstStart("", [template], false)).toBe(false);
    });

    it("does not show once the person has an agent of their own", () => {
        expect(wantsFirstStart("pending", [template, own], false)).toBe(false);
    });

    it("waits for the agent list: an empty one has not loaded", () => {
        expect(wantsFirstStart("pending", [], false)).toBe(false);
    });

    it("comes back when asked for, and not while there is a foreman", () => {
        expect(wantsFirstStart("skipped", [template, own], true)).toBe(true);
        expect(wantsFirstStart("skipped", [template, foreman], true)).toBe(false);
        expect(wantsFirstStart("skipped", [template], false)).toBe(false);
    });
});

describe("foremanFor", () => {
    beforeEach(() => {
        vi.clearAllMocks();
        rpc.content.clear();
        rpc.create.mockImplementation(async (d: { template_id: string }) => ({ definition_id: `from-${d.template_id}`, identity_id: "", memory_id: "", slug: "" }));
        rpc.seat.mockResolvedValue({});
        rpc.remove.mockResolvedValue({});
    });

    it("never launches one AI's foreman for another: the first is removed, then one is made for the second", async () => {
        const made: MadeForeman = {};
        await foremanFor("claude", def({ id: "tpl-claude", is_seeded: 1 }), made);
        const second = await foremanFor("codex", def({ id: "tpl-codex", is_seeded: 1 }), made);
        expect(rpc.remove).toHaveBeenCalledWith({ id: "from-tpl-claude" });
        expect(second.definitionId).toBe("from-tpl-codex");
    });

    it("after a failed step goes on with the agent it has, and writes its note once", async () => {
        const made: MadeForeman = {};
        rpc.create.mockRejectedValueOnce(new Error('an agent named "Foreman" already exists'));
        rpc.seat.mockRejectedValueOnce(new Error("no seat"));
        await expect(foremanFor("claude", template, made)).rejects.toThrow("no seat");
        const again = await foremanFor("claude", template, made);
        await foremanFor("claude", template, made);
        expect(again.name).toBe("Foreman 2");
        expect(rpc.create).toHaveBeenCalledTimes(2);
        expect(rpc.write).toHaveBeenCalledTimes(1);
    });
});
