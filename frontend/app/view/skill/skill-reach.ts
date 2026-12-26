// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import type { SkillCatalogItem } from "@/types/rpc/SkillCatalogItem";

/** Who gets a skill, as the short facts a card shows: every agent, the new ones, or how many it is bound to. */
export function reachFacts(skill: SkillCatalogItem): string[] {
    if (skill.all_agents) return [t("skill.manager.everyAgent")];
    const bound = t("skill.manager.agents", { count: skill.bound_count });
    if (!skill.new_agents) return [bound];
    return skill.bound_count > 0 ? [t("skill.manager.newAgents"), bound] : [t("skill.manager.newAgents")];
}

/** The same in sentences, for a line of prose: each one a sentence without its full stop. */
export function reachSentences(skill: SkillCatalogItem): string[] {
    if (skill.all_agents) return [t("skill.learned.givenEvery")];
    const used = t("skill.manager.usedBy", { count: skill.bound_count });
    if (!skill.new_agents) return [used];
    const given = t("skill.learned.givenNew");
    return skill.bound_count > 0 ? [given, used] : [given];
}
