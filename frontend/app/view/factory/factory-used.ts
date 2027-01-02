// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// When each factory was last opened on this computer, for the "Recently used" order of the factory cards. A board has no
// time of its own to sort by.

const KEY = "factory:used";

export function factoriesUsed(): Record<string, number> {
    try {
        const kept: unknown = JSON.parse(localStorage.getItem(KEY) ?? "{}");
        return kept && typeof kept === "object" ? (kept as Record<string, number>) : {};
    } catch {
        return {};
    }
}

export function markFactoryUsed(slug: string): void {
    try {
        localStorage.setItem(KEY, JSON.stringify({ ...factoriesUsed(), [slug]: Date.now() }));
    } catch {
        // No storage: the cards keep the order by name.
    }
}
