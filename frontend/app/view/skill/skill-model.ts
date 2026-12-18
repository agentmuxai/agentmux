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

    /** The agents a skill is bound to. */
    async boundAgents(skill: SkillCatalogItem): Promise<{ id: string; name: string }[]> {
        return this.probeBoundAgents(skill);
    }

    async deleteSkill(id: string): Promise<void> {
        return this.deleteItem(id);
    }
}
