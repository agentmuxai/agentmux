// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the agent pane's header icon shows, worked out from the pane's meta and the agent's runtime facts: the harness
 * as the main icon (fixed for the agent's life) and the model actually answering as the badge. The badge is the
 * maker of the effective model — the runtime row's model, the same source as Agents status — so an agent moved from
 * Sonnet to an OpenRouter DeepSeek model badges DeepSeek live, without a restart. The header reads it through a memo
 * that compares by value, so the icon is built again only when one of these changes, not on every meta write.
 */

import type { ModelFacts } from "@/app/agent-model/model-tag";
import { labelFromId } from "@/app/agent-model/model-tag";
import type { AgentDefinition } from "@/app/store/rpc-api";

import { PROVIDERS, resolveEffectiveVendor, resolveProviderAlias } from "./providers/catalog";
import { usesOwnModelServer } from "./providers/vendor-env";
import { makerLogoForModelId, modelMakerLogo, readRouteModel, routeModelText, type RouteModel } from "./route-model";

export interface PaneIconInput {
    /** The harness: the main icon. */
    harness: string;
    /** The badge's logo id: the maker of the effective model; "" when the model is known but its maker is not (the badge is not drawn). */
    vendor: string;
    /** Names the model in the tooltip ("DeepSeek V4.1 Flash via OpenRouter"); absent when there is no route's words. */
    modelText?: string;
}

/**
 * The badge a harness draws when no model has told us its maker. It is not the catalog's `supportedVendors`: that names
 * the company (`agy` → "google", which other code uses for service selection and the account brand), while the badge
 * wants the mark of the model the harness actually runs. `agy` only runs Gemini models, so a stopped or not-yet-launched
 * agy agent badges Gemini rather than the Google G.
 */
const HARNESS_BADGE_DEFAULT: Record<string, string> = { agy: "gemini" };

/** The fallback badge vendor for `harness`; a custom endpoint stays "custom", as `resolveEffectiveVendor` says. */
function badgeVendor(harness: string, baseUrl?: string): string {
    const fallback = resolveEffectiveVendor(harness, baseUrl);
    return fallback === "custom" ? fallback : (HARNESS_BADGE_DEFAULT[harness] ?? fallback);
}

/** The harness the pane was launched with: the live row's provider when it has one, else a definition's provider or a quick launch's agent id. */
function paneHarness(meta: Record<string, unknown>, liveProvider?: string | null): string | null {
    const live = liveProvider?.trim();
    if (live) return resolveProviderAlias(live);
    const provider = meta["agentProvider"];
    if (typeof provider === "string" && provider.length > 0) return resolveProviderAlias(provider);
    const agentId = meta["agentId"];
    return typeof agentId === "string" && PROVIDERS[agentId] ? agentId : null;
}

/**
 * The server of its own that the pane's environment points the harness at, if it does: what the pane runs with, so a row
 * drawn with no definition at hand (the Swarm, the tab) knows it too.
 */
function paneServer(meta: Record<string, unknown>, harness: string): string | undefined {
    const env = meta["cmd:env"];
    if (!env || typeof env !== "object") return undefined;
    const name = PROVIDERS[harness]?.baseUrlEnvVar;
    // One entry at a time: the name is matched in any letter case, so the value is the entry's own.
    return Object.entries(env).find(
        (entry): entry is [string, string] => typeof entry[1] === "string" && usesOwnModelServer(name, { [entry[0]]: entry[1] })
    )?.[1];
}

/** The model's own name, or a label built from its id; "" when neither says anything. */
function modelWords(facts: ModelFacts): { id: string; label: string } {
    const id = typeof facts.id === "string" ? facts.id.trim() : "";
    const label = (typeof facts.label === "string" ? facts.label.trim() : "") || (id ? labelFromId(id) : "");
    return { id, label };
}

/**
 * The icon input from the runtime's model facts. The maker comes from the model's id; a model whose maker is not
 * known draws no badge rather than the harness's or the route's mark, and an unknown model keeps the route's words
 * (whose model is still what the pane last knew) but no badge of its own.
 */
function inputFromFacts(harness: string, facts: ModelFacts, routed: RouteModel | null, baseUrl?: string): PaneIconInput {
    const source = typeof facts.source === "string" ? facts.source : "";
    const { id, label } = modelWords(facts);
    if (source === "unknown") {
        return { harness, vendor: "", modelText: routed ? routeModelText(routed) : undefined };
    }
    // Asked for but not confirmed: the pane's own route, when it has one, is still what runs; off a route the harness's
    // maker answers until the switch.
    if (source === "requested") {
        if (routed) return { harness, vendor: modelMakerLogo(routed) ?? "", modelText: routeModelText(routed) };
        return { harness, vendor: badgeVendor(harness, baseUrl) };
    }
    // The route is the live model's only when the pane's meta names that same model: a stale route must not shape the id.
    const routeFor = (value: string): string | undefined => (routed && routed.model === value ? routed.route : undefined);
    const maker =
        (id ? makerLogoForModelId(id, routeFor(id)) : null) ?? (label ? makerLogoForModelId(label, routeFor(label)) : null);
    if (source === "route") {
        const text = label ? (routed && routed.model === id ? routeModelText(routed) : label) : undefined;
        return { harness, vendor: maker ?? "", modelText: text };
    }
    // effective, observed, or a row that predates model_source: the harness's own model, whose id may still name its maker.
    // A custom endpoint is its own vendor whatever the model calls itself: the harness is not talking to the maker.
    const fallback = badgeVendor(harness, baseUrl);
    if (baseUrl) return { harness, vendor: fallback };
    return { harness, vendor: maker ?? fallback };
}

/** The pane's icon input, or null when no agent has launched into it (the header falls back to `agentIcon`). */
export function paneIconInput(
    meta: Record<string, unknown> | null | undefined,
    definitions: readonly AgentDefinition[],
    facts?: ModelFacts | null,
    liveProvider?: string | null
): PaneIconInput | null {
    if (!meta) return null;
    const harness = paneHarness(meta, liveProvider);
    if (!harness) return null;
    const routed = readRouteModel(meta);
    const definition = definitions.find((d) => d.id === meta["agentId"]);
    // A routed pane's address is the route's gateway, which is not a server of the agent's own.
    const baseUrl = definition?.model_vendor_base_url || (routed ? undefined : paneServer(meta, harness));
    if (facts) return inputFromFacts(harness, facts, routed, baseUrl);
    if (routed) return { harness, vendor: modelMakerLogo(routed) ?? "", modelText: routeModelText(routed) };
    return { harness, vendor: badgeVendor(harness, baseUrl) };
}

/**
 * The icon input for a row that may have a pane's meta, a provider string, both or neither (the Swarm's rows). A pane
 * that launched an agent is read by `paneIconInput`, the tab's own rule. Without one, only the provider is known and
 * the icon is that harness with its usual maker, what a pane with no route shows. Nothing known is null: never a guess.
 */
export function iconInputFor(
    meta: Record<string, unknown> | null | undefined,
    provider: string | null | undefined,
    facts?: ModelFacts | null,
    liveProvider?: string | null
): PaneIconInput | null {
    const fromPane = paneIconInput(meta, [], facts, liveProvider);
    if (fromPane) return fromPane;
    return iconInputForProvider(provider, facts, undefined);
}

/** The icon input when only a provider string is known (My Agents' rows), with the runtime's facts when they have any. */
export function iconInputForProvider(
    provider: string | null | undefined,
    facts?: ModelFacts | null,
    baseUrl?: string
): PaneIconInput | null {
    const named = provider?.trim();
    if (!named) return null;
    return iconInputForHarness(resolveProviderAlias(named), facts, baseUrl);
}

/** The icon input for a harness id already resolved (My Agents holds its row's provider as the harness). */
export function iconInputForHarness(
    harness: string | null | undefined,
    facts?: ModelFacts | null,
    baseUrl?: string
): PaneIconInput | null {
    if (!harness) return null;
    if (facts) return inputFromFacts(harness, facts, null, baseUrl);
    return { harness, vendor: badgeVendor(harness, baseUrl) };
}

/** Value equality, for the memo: a meta or runtime write that changed none of these builds no new icon. */
export function samePaneIconInput(a: PaneIconInput | null, b: PaneIconInput | null): boolean {
    if (a == null || b == null) return a === b;
    return a.harness === b.harness && a.vendor === b.vendor && a.modelText === b.modelText;
}
