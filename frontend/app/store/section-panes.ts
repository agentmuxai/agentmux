// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Connectors and Mind (view id `memory`) panes: their view ids, section ids and meta keys, and the helpers
 * that open one on a given section. No components here, so any view can import it without
 * pulling the managers in.
 */

import { sectionKeyOf, type PaneSections } from "@/app/store/pane-sections";
import { t } from "@/app/i18n/i18n";
import { openDestination } from "@/app/deeplinks/open";

export const CONNECTORS_VIEW = "connectors";
export const MEMORY_VIEW = "memory";
export const CONNECTORS_SECTION_KEY = sectionKeyOf(CONNECTORS_VIEW);
export const MEMORY_SECTION_KEY = sectionKeyOf(MEMORY_VIEW);
/** Block meta key for the agent Memory → Personal has open (an agent definition id). */
export const MEMORY_AGENT_KEY = "memory:agent";

export type ConnectorsSection = "accounts" | "mcp" | "remotes" | "assistants";
export type MemorySection = "global" | "personal" | "dreams" | "history" | "metrics" | "skills";

/** Connectors' sections, as its manifest declares them; the instance adds each one's component. */
export const CONNECTORS_SECTIONS: PaneSections<ConnectorsSection> = {
    default: "accounts",
    items: [
        { id: "accounts", get label() { return t("deeplinks.places.connectors.accounts"); }, icon: "key", get tooltip() { return t("sections.connectors.accountsTip"); } },
        { id: "mcp", get label() { return t("deeplinks.places.connectors.mcp"); }, icon: "plug" },
        { id: "remotes", get label() { return t("deeplinks.places.connectors.remotes"); }, icon: "server", get tooltip() { return t("sections.connectors.remotesTip"); } },
        { id: "assistants", get label() { return t("deeplinks.places.connectors.assistants"); }, icon: "robot", get tooltip() { return t("sections.connectors.assistantsTip"); } },
    ],
};

/** Memory's sections, as its manifest declares them; the instance adds each one's component. */
export const MEMORY_SECTIONS: PaneSections<MemorySection> = {
    default: "global",
    items: [
        { id: "global", get label() { return t("deeplinks.places.memory.global"); }, icon: "globe", get tooltip() { return t("sections.memory.globalTip"); } },
        { id: "personal", get label() { return t("deeplinks.places.memory.personal"); }, icon: "book-open", get tooltip() { return t("sections.memory.personalTip"); } },
        { id: "dreams", get label() { return t("deeplinks.places.memory.dreams"); }, icon: "moon", get tooltip() { return t("sections.memory.dreamsTip"); } },
        { id: "history", get label() { return t("deeplinks.places.memory.history"); }, icon: "clock-rotate-left", get tooltip() { return t("sections.memory.historyTip"); } },
        { id: "metrics", get label() { return t("deeplinks.places.memory.metrics"); }, icon: "chart-line", get tooltip() { return t("sections.memory.metricsTip"); } },
        { id: "skills", get label() { return t("deeplinks.places.memory.skills"); }, icon: "bolt" },
    ],
};

/** Opens Connectors at `section`, as the person's own open through the resolver (R15): the one already in this window is shown. */
export async function openConnectors(section: ConnectorsSection = "accounts"): Promise<void> {
    await openDestination({ view: CONNECTORS_VIEW, place: "section", values: { section } }, PERSON);
}

/**
 * Opens Memory at `section`, the same way. With `agentId` it shows that agent's Personal memory (the section is
 * "personal").
 */
export async function openMemory(section: MemorySection = "global", opts?: { agentId?: string }): Promise<void> {
    const params = opts?.agentId ? { agent: opts.agentId } : undefined;
    await openDestination({ view: MEMORY_VIEW, place: "section", values: { section }, params }, PERSON);
}

/** The Settings row that holds the instruction sets (agents.instruction_sets in instruction-sets.tsx). */
export const INSTRUCTION_SETS_ANCHOR = "agents.instruction_sets";

/** Opens Settings > Agents at its Advanced group, where the instruction sets (the stored "bundles") are made, ordered, imported and exported. */
export async function openInstructionSets(): Promise<void> {
    await openDestination({ view: "settings", place: "section", values: { section: "agents" }, anchor: INSTRUCTION_SETS_ANCHOR }, PERSON);
}

const PERSON = { source: { kind: "person", via: "click" } } as const;
