// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Memory → Skills: the skills learned from finished tasks have their own section,
// and a learned skill's details say where it stands, with Archive and Restore
// (docs/specs/SPEC_SKILLS_FROM_COMPLETED_TASKS_2026_12_10.md §8).

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    SkillCatalogListCommand: vi.fn(),
    ListAgentDefinitionsCommand: vi.fn(),
    SkillCatalogListForAgentCommand: vi.fn(),
    SkillLearnedListCommand: vi.fn(),
    SkillLearnedSetArchivedCommand: vi.fn(),
    AppSkillsHereCommand: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn(() => () => {}), muxEventSubscribe: vi.fn(() => () => {}) }));
vi.mock("@/app/store/contextmenu", () => ({ showTextInputContextMenu: vi.fn() }));
vi.mock("@/app/element/markdown", () => ({ Markdown: () => null }));

import { SkillManager } from "./skill-manager";

const catalogSkill = (id: string, name: string) => ({
    id,
    name,
    trigger: "",
    skill_type: "agent-skill",
    description: "",
    content: "",
    is_global: true,
    created_at: 1,
    updated_at: 1,
    bound_count: 0,
    all_agents: false,
    new_agents: false,
});

const learned = (over: Record<string, unknown> = {}) => ({
    id: "k2",
    name: "fix-ci",
    description: "When CI fails on a stale index",
    scope: "agent",
    state: "active",
    agent: "a1",
    taught_by: [12, 40],
    use_count: 0,
    last_used_ms: null,
    ...over,
});

beforeEach(() => {
    Object.values(rpc).forEach((f) => f.mockReset().mockResolvedValue(undefined));
    rpc.SkillCatalogListCommand.mockResolvedValue([catalogSkill("k1", "pdf-extraction"), catalogSkill("k2", "fix-ci")]);
    rpc.ListAgentDefinitionsCommand.mockResolvedValue([{ id: "a1", name: "Korp" }]);
    rpc.SkillCatalogListForAgentCommand.mockResolvedValue([]);
    rpc.SkillLearnedListCommand.mockResolvedValue([learned()]);
    rpc.AppSkillsHereCommand.mockResolvedValue({ items: [] });
});
afterEach(() => cleanup());

describe("learned skills in Memory → Skills", () => {
    it("lists a learned skill once, in its own section, with who has it and what taught it", async () => {
        render(() => <SkillManager />);
        expect(await screen.findByText("Learned")).toBeTruthy();
        expect(screen.getAllByText("fix-ci")).toHaveLength(1);
        expect(screen.getByText("Only Korp")).toBeTruthy();
        expect(screen.getByText("Never used")).toBeTruthy();
        expect(screen.getByText("Tasks #12, #40")).toBeTruthy();
    });

    it("shows no section while nothing has been learned", async () => {
        rpc.SkillLearnedListCommand.mockResolvedValue([]);
        render(() => <SkillManager />);
        await screen.findByText("pdf-extraction");
        expect(screen.queryByText("Learned")).toBeNull();
        expect(screen.getByText("fix-ci")).toBeTruthy();
    });

    it("Archive asks first, then archives through srv and offers Restore", async () => {
        rpc.SkillLearnedSetArchivedCommand.mockResolvedValue({ changed: true });
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        fireEvent.click(screen.getByText("fix-ci"));
        fireEvent.click(await screen.findByRole("button", { name: "Archive" }));
        expect(rpc.SkillLearnedSetArchivedCommand).not.toHaveBeenCalled();
        await screen.findByText("Archive “fix-ci”?");

        rpc.SkillLearnedListCommand.mockResolvedValue([learned({ state: "archived" })]);
        const confirm = screen.getAllByRole("button", { name: "Archive" }).at(-1)!;
        fireEvent.click(confirm);
        await waitFor(() =>
            expect(rpc.SkillLearnedSetArchivedCommand).toHaveBeenCalledWith({}, { skill_id: "k2", archived: true }),
        );
        expect(await screen.findByRole("button", { name: "Restore" })).toBeTruthy();
    });

    it("Restore brings an archived skill back without asking", async () => {
        rpc.SkillLearnedListCommand.mockResolvedValue([learned({ state: "archived" })]);
        rpc.SkillLearnedSetArchivedCommand.mockResolvedValue({ changed: true });
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        fireEvent.click(screen.getByText("fix-ci"));
        fireEvent.click(await screen.findByRole("button", { name: "Restore" }));
        await waitFor(() =>
            expect(rpc.SkillLearnedSetArchivedCommand).toHaveBeenCalledWith({}, { skill_id: "k2", archived: false }),
        );
    });
});
