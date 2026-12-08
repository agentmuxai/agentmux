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

/** The chips an Omarchy card carries: the default star, and whether Omarchy's record says it is signed in. */
export function omarchyTags(agent: OmarchyAgent): TagSpec[] {
    const tags: TagSpec[] = [];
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
                  title: t("agentPicker.omarchy.signedInTitle"),
              }
            : {
                  id: "omarchy-sign-in-needed",
                  label: t("agentPicker.omarchy.signInNeeded"),
                  tone: "warn",
                  group: "plan",
                  title: t("agentPicker.omarchy.signInNeededTitle"),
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
    return { entries, providers };
}

export type OmarchyState = ReturnType<typeof createOmarchy>;
