// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The command palette's search, apart from the modal so it can be tested
// without rendering it. Literal first, like the My Agents filter: typing a
// command's name lists that command, not every command that looks like it.

import type { CommandEntry } from "@/app/store/command-registry";
import { createFuzzySearch, literalFirstSearch } from "@/app/util/fuzzysearch";

// Fuzzy fallback, used only when no command contains the query anywhere.
const FUZZY_KEYS = [
    { name: "label", weight: 0.5 },
    { name: "keywords", weight: 0.15 },
    { name: "detail", weight: 0.1 },
    { name: "category", weight: 0.15 },
    { name: "id", weight: 0.1 },
];

/**
 * Commands matching `query`, best first. A command whose label contains the
 * query comes before one that only matches in its keywords, detail, category
 * or id (so "zoom" lists Zoom In and Zoom Out, then Actual Size, whose id is
 * `view:zoom:reset`; "browser" lists an agent named so, then the agent whose
 * seat says it owns it). Ties keep `commands` order. Only when no command
 * contains the query does fuzzy matching step in, for a typo. Returns
 * `commands` unchanged for a blank query.
 */
export function searchCommands(commands: CommandEntry[], query: string): CommandEntry[] {
    return createCommandSearch(commands)(query);
}

/**
 * The search of one list, for a list searched on every keystroke: the fuzzy index is built the first time a query
 * needs it (nothing contains it) and kept, so a typed typo costs one index per list, not one per character.
 */
export function createCommandSearch(commands: CommandEntry[]): (query: string) => CommandEntry[] {
    const fuzzy = createFuzzySearch(commands, { keys: FUZZY_KEYS });
    return (query) => literalFirstSearch(commands, query, (c) => [c.label, c.keywords, c.detail, c.category, c.id], { keys: FUZZY_KEYS }, fuzzy);
}
