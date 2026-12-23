// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What a run was given, as srv records it with the plan. */
export type RunConsent = { model: boolean; tools: string[]; extraFolders: string[]; exclusions: string[] };

/** A store as the pane lists it (only what the choice needs). */
export type ListedStore = { id: string };

/**
 * The pane's choices for a run that starts from the last one: the stores the person left ticked (a store that is new
 * since then stays listed but unticked), the folders they added, the paths a run was told never to read, and whether a
 * model may be used. A run given no store
 * list read every store: `chosen` is then null, and the pane keeps the ticks it loaded with.
 */
export function choicesFromConsent(consent: RunConsent, stores: ListedStore[]): { chosen: Set<string> | null; folders: string[]; exclusions: string[]; model: boolean } {
    const listed = new Set(stores.map((s) => s.id));
    const chosen = consent.tools.length === 0 ? null : new Set(consent.tools.filter((id) => listed.has(id)));
    return { chosen, folders: [...consent.extraFolders], exclusions: [...consent.exclusions], model: consent.model };
}
