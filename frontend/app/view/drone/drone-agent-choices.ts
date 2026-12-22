// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the Drone's agent picker offers for what has been typed: this machine's agents, those whose name, id or slug holds
// the text first by where it starts. A person's own agents only, never AgentMux's seeded ones. The picker is a plain text box
// with suggestions, so a name that is not in the list can still be written.

import type { AgentDefinition } from "@/app/store/rpc-api";

/** The most suggestions shown at once. */
export const AGENT_CHOICES_MAX = 8;

/** One suggestion: the text it writes into the field, and what the row shows. */
export interface AgentChoice {
    value: string;
    name: string;
    slug: string;
    provider: string;
}

/**
 * The agents to suggest for `query`. `writes` is what choosing one puts in the field: the agent's `slug` (its id, which
 * a message or a task is addressed by) or its display `name`. Names that start with the text come before ones that hold
 * it, then by name. With nothing typed, every agent.
 */
export function agentChoices(list: readonly AgentDefinition[], query: string, writes: "slug" | "name"): AgentChoice[] {
    const q = query.trim().toLowerCase();
    const rank = (a: AgentDefinition): number => {
        if (q === "") return 1;
        const hay = [a.name, a.slug, a.id].map((s) => (s ?? "").toLowerCase());
        if (hay.some((h) => h.startsWith(q))) return 0;
        return hay.some((h) => h.includes(q)) ? 1 : 2;
    };
    return list
        .filter((a) => !a.is_seeded && rank(a) < 2)
        .sort((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name))
        .slice(0, AGENT_CHOICES_MAX)
        .map((a) => ({ value: writes === "slug" ? a.slug || a.id : a.name, name: a.name, slug: a.slug || a.id, provider: a.provider }));
}
