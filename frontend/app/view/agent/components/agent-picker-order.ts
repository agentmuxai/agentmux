// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The order of the "New from template" cards: A to Z for a new person, and what they use and install moves to the top.
//
//   1. the harnesses they use (an agent of their own on it), the most used first, then the most recently changed;
//   2. then those whose CLI is installed, unused;
//   3. then everything else.
// Each group is A to Z by the name the card shows. The installed group counts only once every check has answered, so
// the cards do not jump about under the cursor while they come in.

import type { AgentDefinition } from "@/app/store/rpc-api";
import { getCliCatalogEntry } from "../defaults/cli-catalog";

/** The name a template's card shows: the harness's own name, else the template's. */
export function cardTitle(template: AgentDefinition): string {
    return getCliCatalogEntry(template.provider)?.displayName || template.name;
}

const byName = (a: AgentDefinition, b: AgentDefinition): number =>
    cardTitle(a).localeCompare(cardTitle(b), undefined, { sensitivity: "base", numeric: true });

/** What the person has made on each harness: how many agents of their own, and when the latest changed. */
function usageByProvider(agents: readonly AgentDefinition[]): Map<string, { count: number; latest: number }> {
    const usage = new Map<string, { count: number; latest: number }>();
    for (const a of agents) {
        if (a.is_seeded === 1) continue;
        const seen = usage.get(a.provider) ?? { count: 0, latest: 0 };
        usage.set(a.provider, { count: seen.count + 1, latest: Math.max(seen.latest, a.updated_at || a.created_at || 0) });
    }
    return usage;
}

/**
 * `templates` in card order. `agents` is every definition the picker knows (the person's own among them), and
 * `installed` the CLI checks by template id; `installedKnown` says every check has answered.
 */
export function orderTemplates(
    templates: readonly AgentDefinition[],
    agents: readonly AgentDefinition[],
    installed: Record<string, boolean | undefined>,
    installedKnown: boolean
): AgentDefinition[] {
    const usage = usageByProvider(agents);
    const tier = (a: AgentDefinition): number => {
        if (usage.has(a.provider)) return 0;
        return installedKnown && installed[a.id] === true ? 1 : 2;
    };
    return [...templates].sort((a, b) => {
        const ta = tier(a);
        const tb = tier(b);
        if (ta !== tb) return ta - tb;
        if (ta === 0) {
            const ua = usage.get(a.provider)!;
            const ub = usage.get(b.provider)!;
            if (ua.count !== ub.count) return ub.count - ua.count;
            if (ua.latest !== ub.latest) return ub.latest - ua.latest;
        }
        return byName(a, b);
    });
}
