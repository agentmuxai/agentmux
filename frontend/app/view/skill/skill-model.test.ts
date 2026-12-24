// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// SkillCatalogModel — the Memory → Skills model. Scoped to
// the reactive-updates wiring added by
// docs/specs/SPEC_ARMORY_REACTIVE_UPDATES_2026_09_02.md; this model had no
// prior test coverage, and full CRUD coverage is out of scope here.

import { beforeEach, describe, expect, test, vi } from "vitest";

const skillCatalogListMock = vi.fn().mockResolvedValue([]);
const skillCatalogDeleteMock = vi.fn().mockResolvedValue({});
const listAgentDefinitionsMock = vi.fn().mockResolvedValue([]);
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SkillCatalogListCommand: (...args: unknown[]) => skillCatalogListMock(...args),
        SkillCatalogDeleteCommand: (...args: unknown[]) => skillCatalogDeleteMock(...args),
        ListAgentDefinitionsCommand: (...args: unknown[]) => listAgentDefinitionsMock(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

// Same hub pattern bundle-skill-model.test.ts / global-bundle-model.test.ts use.
const mpsHub = vi.hoisted(() => ({ handlers: new Map<string, (e: unknown) => void>() }));
vi.mock("@/app/store/mps", async () => {
    const { isNoPayloadMuxEvent } = await vi.importActual<typeof import("@/app/store/mps-events.generated")>("@/app/store/mps-events.generated");
    const mock = {
        muxEventSubscribe: vi.fn((sub: { eventType: string; handler: (e: unknown) => void }) => {
            mpsHub.handlers.set(sub.eventType, sub.handler);
            return () => mpsHub.handlers.delete(sub.eventType);
        }),
    };
    // As the real onMuxEvent: a typed subscription is a muxEventSubscribe whose handler gets the data.
    const onMuxEvent = (eventType: string, handler: (data: unknown, event: unknown) => void, scope?: string) =>
        (mock.muxEventSubscribe as (sub: unknown) => () => void)({ eventType, scope, handler: (e: any) => { if (e?.data != null) handler(e.data, e); else if (isNoPayloadMuxEvent(eventType)) handler(null, e); } } as any);
    return { ...mock, onMuxEvent };
});

import { SkillCatalogModel, triggerProblem } from "./skill-model";

beforeEach(() => {
    skillCatalogListMock.mockClear();
    skillCatalogListMock.mockResolvedValue([]);
    listAgentDefinitionsMock.mockClear();
    listAgentDefinitionsMock.mockResolvedValue([]);
    mpsHub.handlers.clear();
});

describe("SkillCatalogModel — reactive updates", () => {
    test("subscribes to skills:changed and refreshes on it", async () => {
        const model = new SkillCatalogModel();
        await Promise.resolve();
        skillCatalogListMock.mockClear();

        mpsHub.handlers.get("skills:changed")?.({});
        await Promise.resolve();

        expect(skillCatalogListMock).toHaveBeenCalledTimes(1);
    });

    test("an unrelated event type does not trigger a refresh", async () => {
        new SkillCatalogModel();
        await Promise.resolve();
        skillCatalogListMock.mockClear();

        mpsHub.handlers.get("mcp:changed")?.({});
        await Promise.resolve();

        expect(skillCatalogListMock).not.toHaveBeenCalled();
    });

    test("unsubscribes on dispose", async () => {
        const model = new SkillCatalogModel();
        await Promise.resolve();
        expect(mpsHub.handlers.has("skills:changed")).toBe(true);

        model.dispose();

        expect(mpsHub.handlers.has("skills:changed")).toBe(false);
    });
});

// The same cases as srv's rule (`skill_command.rs`), which refuses a trigger the page let through.
describe("a slash command's trigger", () => {
    const problem = (trigger: string, skill_type = "prompt") => triggerProblem({ trigger, skill_type });

    test.each(["", "  ", "review", "/review", " /code-review ", "v1.2", "überprüfen"])("%j is fine", (trigger) => {
        expect(problem(trigger)).toBeNull();
    });

    test.each(["When reviewing a PR?", "on a PDF", "a:b", "a*", "../evil", "sub/evil", "sub\\evil", "//x", "/", ".", ".hidden", "a.", "x".repeat(61)])(
        "%j is not a command's name",
        (trigger) => {
            expect(problem(trigger)).not.toBeNull();
        }
    );

    test("an Agent Skill's is not looked at", () => {
        expect(problem("When reviewing a PR?", "agent-skill")).toBeNull();
    });
});

describe("SkillCatalogModel — deleting", () => {
    const draft = (id?: string) => ({ id, name: "B", trigger: "", skill_type: "prompt", description: "", content: "unsaved" });

    test("keeps the draft of another skill, and a new one", async () => {
        const model = new SkillCatalogModel();
        model.setSelectedId("b");
        model.setDraft(draft("b"));
        await model.deleteSkill("a");
        expect(model.draftAtom()?.content).toBe("unsaved");
        expect(model.selectedIdAtom()).toBe("b");

        model.setDraft(draft(undefined));
        await model.deleteSkill("a");
        expect(model.draftAtom()?.content).toBe("unsaved");
    });

    test("drops the draft of the skill deleted", async () => {
        const model = new SkillCatalogModel();
        model.setSelectedId("b");
        model.setDraft(draft("b"));
        await model.deleteSkill("b");
        expect(model.draftAtom()).toBeNull();
        expect(model.selectedIdAtom()).toBeNull();
    });
});
