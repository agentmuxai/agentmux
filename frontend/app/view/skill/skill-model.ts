// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * SkillCatalogModel — view model for Memory → Skills: the skill adapter of
 * the shared {@link CatalogModel} (`catalog/catalog-model.ts`), driving
 * list + create/edit/delete, binding a global skill to an agent, and who
 * it reaches, over the window-scoped `skill.catalog.*` MuxAPI
 * (crates/srv/src/server/app_api/skill.rs). Every row here is global by
 * construction; per-agent private skills are not built.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { WpsEvent } from "@/app/store/mps-events";
import type { Skill } from "@/types/rpc/Skill";
import type { SkillCatalogItem } from "@/types/rpc/SkillCatalogItem";
import { CatalogModel } from "@/app/view/catalog/catalog-model";
import { t } from "@/app/i18n/i18n";

// Named so the mux-events gate sees the typed subscription plumbing.
const skillsChanged = WpsEvent.SkillsChanged;

export interface SkillDraft {
    id?: string;
    name: string;
    trigger: string;
    skill_type: string;
    description: string;
    content: string;
}

/** What is wrong with a slash command's trigger, for the line under its field, or `null`. The same rule as srv's
 *  (`skill_command::to_save`), which refuses it too: the trigger names the command and its file. */
export function triggerProblem(draft: Pick<SkillDraft, "trigger" | "skill_type">): string | null {
    if (draft.skill_type === "agent-skill") return null;
    const name = draft.trigger.trim().replace(/^\//, "").trim();
    if (!name && !draft.trigger.trim()) return null;
    // eslint-disable-next-line no-control-regex
    const fits = /^[^\s./\\:*?"<>|\x00-\x1f][^\s/\\:*?"<>|\x00-\x1f]{0,59}$/u.test(name) && !name.endsWith(".");
    return fits ? null : t("skill.manager.triggerProblem");
}

function emptySkillDraft(): SkillDraft {
    return { id: undefined, name: "", trigger: "", skill_type: "prompt", description: "", content: "" };
}

function draftFromSkill(s: Skill): SkillDraft {
    return {
        id: s.id,
        name: s.name,
        trigger: s.trigger,
        skill_type: s.skill_type,
        description: s.description,
        content: s.content,
    };
}

export class SkillCatalogModel extends CatalogModel<SkillCatalogItem, SkillDraft, Skill> {
    skillsAtom = this.itemsAtom;

    constructor() {
        super({
            changedEvent: skillsChanged,
            loadFailedPrefix: "Failed to load skills",
            list: () => RpcApi.SkillCatalogListCommand(TabRpcClient, {}),
            upsert: (draft) =>
                RpcApi.SkillCatalogUpsertCommand(TabRpcClient, {
                    id: draft.id,
                    name: draft.name.trim(),
                    trigger: draft.trigger,
                    skill_type: draft.skill_type || "prompt",
                    description: draft.description,
                    content: draft.content,
                }),
            remove: async (id) => {
                await RpcApi.SkillCatalogDeleteCommand(TabRpcClient, { id });
            },
            bind: async (skillId, agentId) => {
                await RpcApi.SkillCatalogBindCommand(TabRpcClient, { agent_id: agentId, skill_id: skillId });
            },
            unbind: async (skillId, agentId) => {
                await RpcApi.SkillCatalogUnbindCommand(TabRpcClient, { agent_id: agentId, skill_id: skillId });
            },
            emptyDraft: emptySkillDraft,
            draftFrom: draftFromSkill,
            validateDraft: triggerProblem,
            isBoundTo: async (skill, agentId) => {
                const list = await RpcApi.SkillCatalogListForAgentCommand(TabRpcClient, { agent_id: agentId });
                return list.some((s) => s.id === skill.id && s.bound_to_agent);
            },
        });
    }

    /** Who a skill reaches beyond its binds: every agent, and/or every agent created from now on. */
    async setReach(skillId: string, allAgents: boolean, newAgents: boolean): Promise<void> {
        this.setError(null);
        try {
            await RpcApi.SkillCatalogSetReachCommand(TabRpcClient, {
                skill_id: skillId,
                all_agents: allAgents,
                new_agents: newAgents,
            });
            await this.refresh();
        } catch (e) {
            this.setError(`Couldn't change who gets this skill: ${(e as Error).message ?? e}`);
        }
    }

    /** Archive a learned skill, so no agent is given it, or restore it. */
    async setLearnedArchived(skillId: string, archived: boolean): Promise<void> {
        this.setError(null);
        try {
            await RpcApi.SkillLearnedSetArchivedCommand(TabRpcClient, { skill_id: skillId, archived });
            await this.refresh();
        } catch (e) {
            const key = archived ? "skill.learned.archiveFailed" : "skill.learned.restoreFailed";
            this.setError(t(key, { error: String((e as Error).message ?? e) }));
        }
    }

    /** The agents a skill is bound to. */
    async boundAgents(skill: SkillCatalogItem): Promise<{ id: string; name: string }[]> {
        return this.probeBoundAgents(skill);
    }

    async deleteSkill(id: string): Promise<void> {
        return this.deleteItem(id);
    }
}
