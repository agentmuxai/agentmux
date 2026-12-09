// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The picker's "On this computer (Omarchy)" group: which of Omarchy's agents AgentMux can run here, each paired with the
// template a click opens. Only on Omarchy: srv answers `present: false` anywhere else and the group never shows.
// No credential is read: the sign-in state is Omarchy's own display record (srv's `omarchy.detect`).
//
// reactive-coverage: one-shot Omarchy being installed, and which of its agents are on PATH, are read when the picker opens; a new picker asks again, and nothing here changes while one is open.

import { RpcApi } from "@/app/store/rpc-api";
import type { AgentDefinition } from "@/app/store/rpc-api";
import type { OmarchyAgent } from "@/types/rpc/OmarchyAgent";
import type { OmarchyDetectResult } from "@/types/rpc/OmarchyDetectResult";
import { TabRpcClient } from "@/app/store/rpc-util";
import { t } from "@/app/i18n/i18n";
import type { TagSpec } from "@/app/element/ui";
import { createMemo, createSignal, onMount, type Accessor } from "solid-js";

/** One agent of the group: what Omarchy says about it, and the AgentMux template a click on it opens. */
export interface OmarchyEntry {
    omarchy: OmarchyAgent;
    template: AgentDefinition;
}

/**
 * The entries to show. An agent whose harness has no template in the picker (hidden, or removed) is left out: there is
 * nothing for a click to open. Omarchy's default agent comes first; the rest keep Omarchy's order.
 */
export function omarchyEntries(result: OmarchyDetectResult | undefined, templates: readonly AgentDefinition[]): OmarchyEntry[] {
    if (!result?.present) return [];
    const entries: OmarchyEntry[] = [];
    for (const omarchy of result.agents) {
        const template = templates.find((a) => a.provider === omarchy.providerId);
        if (template) entries.push({ omarchy, template });
    }
    return [...entries.filter((e) => e.omarchy.isDefault), ...entries.filter((e) => !e.omarchy.isDefault)];
}

/** The Omarchy card that opens first: the person's default, when AgentMux can run this computer's copy of it. */
export function omarchyDefaultEntry(entries: readonly OmarchyEntry[]): OmarchyEntry | undefined {
    return entries.find((e) => e.omarchy.isDefault && e.omarchy.runsFromPath);
}

/**
 * What the group says about the default agent, when the person should know something: they chose none ("none"), or the one
 * they chose is not an agent AgentMux can run ("unsupported", with Omarchy's name for it). Nothing when a listed agent is it.
 */
export type OmarchyDefaultNote = { kind: "none" } | { kind: "unsupported"; name: string };

export function omarchyDefaultNote(result: OmarchyDetectResult | undefined, entries: readonly OmarchyEntry[]): OmarchyDefaultNote | undefined {
    if (!result?.present || entries.length === 0) return undefined;
    if (entries.some((e) => e.omarchy.isDefault)) return undefined;
    return result.defaultAgent ? { kind: "unsupported", name: result.defaultAgent } : { kind: "none" };
}

/**
 * The harnesses whose agent made from an Omarchy card uses the sign-in the person already has, switched in Omarchy's
 * agents panel. Mirrors srv's `omarchy::signs_in_where_omarchy_does`.
 */
const SIGNS_IN_AT_HOME = new Set(["claude", "codex", "grok"]);

/** The chips an Omarchy card carries: the default star, and whether Omarchy's record says it is signed in. */
export function omarchyTags(agent: OmarchyAgent): TagSpec[] {
    const tags: TagSpec[] = [];
    const atHome = SIGNS_IN_AT_HOME.has(agent.providerId);
    if (agent.isDefault) {
        tags.push({ id: "omarchy-default", label: t("agentPicker.omarchy.default"), tone: "accent", icon: "star", group: "plan" });
    }
    tags.push(
        agent.signedIn
            ? {
                  id: "omarchy-signed-in",
                  label: agent.tierLabel ? t("agentPicker.omarchy.signedInTier", { tier: agent.tierLabel }) : t("agentPicker.omarchy.signedIn"),
                  tone: "ok",
                  icon: "circle-check",
                  group: "plan",
                  title: t(atHome ? "agentPicker.omarchy.signedInHomeTitle" : "agentPicker.omarchy.signedInTitle"),
              }
            : {
                  id: "omarchy-sign-in-needed",
                  label: t("agentPicker.omarchy.signInNeeded"),
                  tone: "warn",
                  group: "plan",
                  title: t(atHome ? "agentPicker.omarchy.signInNeededHomeTitle" : "agentPicker.omarchy.signInNeededTitle"),
              }
    );
    return tags;
}

/** Ask srv once, when the picker opens. A failed call is the same as "not Omarchy": the group stays away. */
export function createOmarchy(offered: Accessor<AgentDefinition[]>) {
    const [result, setResult] = createSignal<OmarchyDetectResult | undefined>(undefined);
    onMount(() => {
        void (async () => {
            try {
                setResult(await RpcApi.OmarchyDetectCommand(TabRpcClient));
            } catch {
                setResult(undefined);
            }
        })();
    });
    const entries = createMemo(() => omarchyEntries(result(), offered()));
    /** The harnesses with an Omarchy card: their New Agent cards say "(AgentMux)" so the two read apart. */
    const providers = createMemo(() => new Set(entries().map((e) => e.omarchy.providerId)));
    /** The card that takes the keyboard when the picker opens, so Enter starts the person's Omarchy default. */
    const defaultEntry = createMemo(() => omarchyDefaultEntry(entries()));
    const defaultNote = createMemo(() => omarchyDefaultNote(result(), entries()));
    /** Omarchy's version, shown beside the group's name when pacman's record of it could be read. */
    const version = createMemo(() => result()?.version ?? undefined);
    return { entries, providers, defaultEntry, defaultNote, version };
}

export type OmarchyState = ReturnType<typeof createOmarchy>;
