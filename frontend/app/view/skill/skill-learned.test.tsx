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

import { learnedFacts } from "./skill-learned";
import { SkillManager } from "./skill-manager";
import { reachSentences } from "./skill-reach";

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
    rpc.SkillCatalogListCommand.mockResolvedValue([catalogSkill("k1", "pdf-extraction"), { ...catalogSkill("k2", "fix-ci"), bound_count: 1 }]);
    rpc.ListAgentDefinitionsCommand.mockResolvedValue([{ id: "a1", name: "Korp", provider: "claude" }]);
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
        expect(screen.getByText("Learned from Korp")).toBeTruthy();
        expect(screen.getByText("No use seen")).toBeTruthy();
        expect(screen.getByText("Tasks #12, #40")).toBeTruthy();
    });

    it("says who has it by its reach, and that use is not measured where it is not", () => {
        const agents = [
            { id: "a1", name: "Korp", provider: "codex" },
            { id: "a2", name: "Pulp", provider: "claude" },
        ];
        const skill = (over: Record<string, unknown>) => ({ ...catalogSkill("k2", "fix-ci"), bound_count: 1, ...over });
        const facts = (item: Record<string, unknown>, over: Record<string, unknown> = {}) =>
            learnedFacts(learned(item) as never, agents, skill(over) as never);
        expect(facts({})).toEqual(["1 agent", "Learned from Korp", "Use not measured", "Tasks #12, #40"]);
        expect(facts({ agent: "a2" })[2]).toBe("No use seen");
        expect(facts({ agent: "a2" }, { bound_count: 2 }).slice(0, 3)).toEqual(["2 agents", "Learned from Pulp", "Use not measured"]);
        expect(facts({ agent: "a2" }, { all_agents: true }).slice(0, 3)).toEqual(["Every agent", "Learned from Pulp", "Use not measured"]);
        expect(facts({ use_count: 3, last_used_ms: Date.now() })[2]).toContain("Used 3 times");
    });

    it("shows no section while nothing has been learned", async () => {
        rpc.SkillLearnedListCommand.mockResolvedValue([]);
        render(() => <SkillManager />);
        await screen.findByText("pdf-extraction");
        expect(screen.queryByText("Learned")).toBeNull();
        expect(screen.getByText("fix-ci")).toBeTruthy();
    });

    it("says in a learned skill's details who has it in sentences, not as the card's short facts", async () => {
        rpc.SkillCatalogListCommand.mockResolvedValue([{ ...catalogSkill("k2", "fix-ci"), new_agents: true, bound_count: 1 }]);
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        fireEvent.click(screen.getByText("fix-ci"));
        const line = (await screen.findByText("Learned from finished tasks")).nextElementSibling!;
        expect(line.textContent).toContain("Given to new agents. Used by 1 agent. Learned from Korp.");
    });

    it("does not say who is given an archived skill: no agent is", async () => {
        rpc.SkillCatalogListCommand.mockResolvedValue([{ ...catalogSkill("k2", "fix-ci"), new_agents: true, bound_count: 1 }]);
        rpc.SkillLearnedListCommand.mockResolvedValue([learned({ state: "archived" })]);
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        // Not on its card in the list either (the details replace the list once opened).
        expect(screen.getByText("fix-ci").closest(".skill-card")!.textContent).not.toMatch(/New agents|Every agent|\d agents?/);
        fireEvent.click(screen.getByText("fix-ci"));
        const line = (await screen.findByText("Learned from finished tasks")).nextElementSibling!;
        expect(line.textContent).toContain("Learned from Korp.");
        expect(line.textContent).not.toMatch(/Given to|Used by/);
        expect(screen.getByText("Archived: no agent is given it.")).toBeTruthy();
        // Nor does the line under its name.
        const details = document.querySelector(".agent-primitive-modal-readonly")!;
        expect(details.textContent).not.toMatch(/Given to|Used by/);
    });

    it.each([
        ["active", "Archive", "Couldn't archive this skill: boom"],
        ["archived", "Restore", "Couldn't restore this skill: boom"],
    ])("says why when %s skill's %s fails", async (state, button, message) => {
        rpc.SkillLearnedListCommand.mockResolvedValue([learned({ state })]);
        rpc.SkillLearnedSetArchivedCommand.mockRejectedValue(new Error("boom"));
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        fireEvent.click(screen.getByText("fix-ci"));
        fireEvent.click(await screen.findByRole("button", { name: button }));
        if (button === "Archive") {
            await screen.findByText("Archive “fix-ci”?");
            fireEvent.click(screen.getAllByRole("button", { name: "Archive" }).at(-1)!);
        }
        expect(await screen.findByText(message)).toBeTruthy();
    });

    it.each([
        [{ all_agents: true, bound_count: 2 }, ["Given to every agent"]],
        [{ new_agents: true }, ["Given to new agents"]],
        [{ new_agents: true, bound_count: 2 }, ["Given to new agents", "Used by 2 agents"]],
        [{ bound_count: 1 }, ["Used by 1 agent"]],
        [{}, ["Used by 0 agents"]],
    ])("puts the reach %o into sentences", (over, sentences) => {
        expect(reachSentences({ ...catalogSkill("k2", "fix-ci"), ...over } as never)).toEqual(sentences);
    });

    it("asks to archive as a confirmation, not as a permission", async () => {
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        fireEvent.click(screen.getByText("fix-ci"));
        fireEvent.click(await screen.findByRole("button", { name: "Archive" }));
        const panel = (await screen.findByText("Archive “fix-ci”?")).closest("[data-prompt-class]")!;
        expect(panel.getAttribute("data-prompt-class")).toBe("confirm");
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

    it("opens and archives a learned skill that is not in the global catalog", async () => {
        rpc.SkillCatalogListCommand.mockResolvedValue([catalogSkill("k1", "pdf-extraction")]);
        rpc.SkillLearnedSetArchivedCommand.mockResolvedValue({ changed: true });
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        fireEvent.click(screen.getByText("fix-ci"));
        expect(await screen.findByText("Learned from finished tasks")).toBeTruthy();
        expect(screen.getByText("When CI fails on a stale index")).toBeTruthy();

        fireEvent.click(await screen.findByRole("button", { name: "Archive" }));
        await screen.findByText("Archive “fix-ci”?");
        rpc.SkillLearnedListCommand.mockResolvedValue([learned({ state: "archived" })]);
        fireEvent.click(screen.getAllByRole("button", { name: "Archive" }).at(-1)!);
        await waitFor(() =>
            expect(rpc.SkillLearnedSetArchivedCommand).toHaveBeenCalledWith({}, { skill_id: "k2", archived: true }),
        );
        expect(await screen.findByRole("button", { name: "Restore" })).toBeTruthy();
    });

    it("switches a learned skill opened before the catalog loads to the full catalog view once the catalog arrives", async () => {
        let resolveCatalog!: (skills: ReturnType<typeof catalogSkill>[]) => void;
        rpc.SkillCatalogListCommand.mockReturnValue(
            new Promise((resolve) => {
                resolveCatalog = resolve;
            }),
        );
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        fireEvent.click(screen.getByText("fix-ci"));
        expect(await screen.findByText("Learned from finished tasks")).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();

        resolveCatalog([
            catalogSkill("k1", "pdf-extraction"),
            { ...catalogSkill("k2", "fix-ci"), bound_count: 1, content: "Run the index check first." },
        ]);
        expect(await screen.findByRole("button", { name: "Edit" })).toBeTruthy();
        expect(screen.getByRole("button", { name: "Delete" })).toBeTruthy();
    });

    it("keeps the open learned skill visible when reloading the learned list fails", async () => {
        rpc.SkillCatalogListCommand.mockResolvedValue([catalogSkill("k1", "pdf-extraction")]);
        rpc.SkillLearnedSetArchivedCommand.mockResolvedValue({ changed: true });
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        fireEvent.click(screen.getByText("fix-ci"));
        expect(await screen.findByText("Learned from finished tasks")).toBeTruthy();

        fireEvent.click(await screen.findByRole("button", { name: "Archive" }));
        await screen.findByText("Archive “fix-ci”?");
        rpc.SkillLearnedListCommand.mockRejectedValueOnce(new Error("temporary failure"));
        fireEvent.click(screen.getAllByRole("button", { name: "Archive" }).at(-1)!);
        await waitFor(() =>
            expect(rpc.SkillLearnedSetArchivedCommand).toHaveBeenCalledWith({}, { skill_id: "k2", archived: true }),
        );
        // Wait for the failed refresh to settle; the detail view must stay open instead of closing.
        await waitFor(() => expect(rpc.SkillLearnedListCommand).toHaveBeenCalledTimes(2));
        await new Promise((r) => setTimeout(r, 20));
        expect(screen.getByText("Learned from finished tasks")).toBeTruthy();
    });

    it("ignores an older learned-list reload that finishes after a newer one", async () => {
        rpc.SkillCatalogListCommand.mockResolvedValue([catalogSkill("k1", "pdf-extraction")]);
        rpc.SkillLearnedSetArchivedCommand.mockResolvedValue({ changed: true });
        render(() => <SkillManager />);
        await screen.findByText("Learned");
        fireEvent.click(screen.getByText("fix-ci"));
        expect(await screen.findByText("Learned from finished tasks")).toBeTruthy();

        let resolveStale!: (items: ReturnType<typeof learned>[]) => void;
        rpc.SkillLearnedListCommand.mockReturnValueOnce(
            new Promise((resolve) => {
                resolveStale = resolve;
            }),
        );
        // Trigger first reload (stays pending).
        fireEvent.click(await screen.findByRole("button", { name: "Archive" }));
        await screen.findByText("Archive “fix-ci”?");
        fireEvent.click(screen.getAllByRole("button", { name: "Archive" }).at(-1)!);
        await waitFor(() => expect(rpc.SkillLearnedListCommand).toHaveBeenCalledTimes(2));

        // Trigger second reload while the first is still in flight; this newer one finishes first.
        rpc.SkillLearnedListCommand.mockResolvedValueOnce([learned({ state: "archived" })]);
        fireEvent.click(await screen.findByRole("button", { name: "Archive" }));
        await screen.findByText("Archive “fix-ci”?");
        fireEvent.click(screen.getAllByRole("button", { name: "Archive" }).at(-1)!);
        expect(await screen.findByRole("button", { name: "Restore" })).toBeTruthy();

        // Now the older reload settles late without k2; it must not overwrite lastLearned or close the open skill.
        resolveStale([]);
        await new Promise((r) => setTimeout(r, 20));
        expect(screen.getByText("Learned from finished tasks")).toBeTruthy();
        expect(screen.getByRole("button", { name: "Restore" })).toBeTruthy();
    });
});
