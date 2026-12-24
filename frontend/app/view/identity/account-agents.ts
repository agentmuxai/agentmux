// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Which agents use an account, read from the link rows
// (docs/specs/SPEC_DROP_THE_AGENT_STASH_2026_10_24.md §3).

import { createSignal } from "solid-js";

import type { AgentDefinition } from "@/app/store/rpc-api";
import { parseAgentAccounts } from "./identity-model";

/** An agent using an account. `providers` are its link rows for the account,
 *  as stored (a legacy alias stays an alias): none means the agent is only in
 *  the old `agent.accounts` index, which has no link to remove. */
export interface AccountAgent {
    id: string;
    name: string;
    providers: string[];
}

// srv announces a removed link only per agent, so every list built from the
// links (the cards' counts, an open card's agents) reloads on this instead.
const [linksRevision, setLinksRevision] = createSignal(0);
export { linksRevision };

/** A bind landed somewhere: lists built from the links reload. */
export const notifyLinksChanged = (): void => void setLinksRevision((n) => n + 1);

/** The agents using `account`: its link rows (what a launch uses), the agents
 *  made from a template that uses it, and the legacy index, by name, ordered as
 *  found. `links` is the all-agents link list the caller fetched. */
export function agentsUsingAccount(
    accountId: string,
    agents: AgentDefinition[],
    links: { agent_id: string; account_id: string; provider: string }[]
): AccountAgent[] {
    const byId = new Map(agents.map((a) => [a.id, a.name] as const));
    const out = new Map<string, AccountAgent>();
    for (const l of links) {
        if (l.account_id !== accountId) continue;
        const entry = out.get(l.agent_id) ?? {
            id: l.agent_id,
            name: byId.get(l.agent_id) ?? l.agent_id,
            providers: [],
        };
        entry.providers.push(l.provider);
        out.set(l.agent_id, entry);
    }
    // An agent with no link of its own launches with its seeded template's (srv's `effective_identity_links`). It has
    // no link row, so no providers.
    const linked = new Set(links.map((l) => l.agent_id));
    const templates = new Set(agents.filter((a) => a.is_seeded === 1 && out.has(a.id)).map((a) => a.id));
    for (const a of agents) {
        if (out.has(a.id)) continue;
        const inherits = !linked.has(a.id) && templates.has(a.parent_id);
        if (inherits || Object.values(parseAgentAccounts(a)).includes(accountId)) {
            out.set(a.id, { id: a.id, name: a.name, providers: [] });
        }
    }
    return [...out.values()];
}
