// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The model panel's routes: every model of every route that serves the agent's harness, beside the harness's own
 * models, and the pick that moves the agent there (docs/specs/SPEC_AGENT_MODEL_ROUTES_ANY_MODEL_SPAWN_AND_SWITCH_2026_11_06.md
 * section 7a). srv decides what can be picked and why not (`agent.model.panel`) and does the move (`agent.model.switch`);
 * this builds the rows from its answer.
 */

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AgentModelPanel } from "@/types/rpc/AgentModelPanel";
import type { AgentModelPanelModel } from "@/types/rpc/AgentModelPanelModel";
import type { AgentModelPanelRoute } from "@/types/rpc/AgentModelPanelRoute";
import type { AgentModelSwitchResult } from "@/types/rpc/AgentModelSwitchResult";
import { createSignal } from "solid-js";
import type { AgentRuntimeDropupProps, OptionRow } from "./runtime-dropup-options";

/** The pane meta key srv writes at every launch with the model that really answers; absent off a route. */
const ROUTE_MODEL_META_KEY = "agent:route_model";
const SWITCH_TIMEOUT_MS = 120_000;

const ATTACHMENT_NODES: ReadonlySet<string> = new Set(["user_message", "jekt_message", "system_note"]);

/** How many images the conversation holds: those the user attached, a jekt carried, or an "Earlier message" note lists. A text-only model reads none; other files reach it as text. */
export function countImages(nodes: ReadonlyArray<{ type: string; attachments?: ReadonlyArray<{ image?: boolean }> }>): number {
    return nodes.reduce(
        (n, node) => n + (ATTACHMENT_NODES.has(node.type) ? (node.attachments?.filter((a) => a.image).length ?? 0) : 0),
        0
    );
}

/** The row value of "go back to where the agent was". */
export const BACK_VALUE = "back";
const ROUTE_PREFIX = "route:";
const COMPACT_PREFIX = "compact:";
const MORE_PREFIX = "more:";

/** The row value of the choice to start a fresh session on the new model instead of resuming the conversation. */
export const FRESH_VALUE = "fresh";

/** The fresh-session choice's row: off, the conversation is resumed on the new model; on, the new model starts with a short note and the conversation stays in the record. */
export function freshRow(on: boolean): OptionRow {
    return {
        section: "model",
        value: FRESH_VALUE,
        label: t("agentModelPanel.freshLabel"),
        description: on
            ? t("agentModelPanel.freshOn")
            : t("agentModelPanel.freshOff"),
        detail: t("agentModelPanel.freshDetail"),
        current: on,
        setApart: true,
    };
}

/** How many of a route's models its list in the panel shows: the first ones in the order srv lists them (the route's curated order, its default first). */
const TOP_ROUTE_MODELS = 12;

/** The row value of a route's own row at the bottom of the panel, which opens and closes its list. */
export const disclosureValue = (route: string) => `${MORE_PREFIX}${route}`;

/** The route a disclosure row value names, or null for any other row. */
export function parseDisclosureValue(value: string): string | null {
    return value.startsWith(MORE_PREFIX) && value.length > MORE_PREFIX.length ? value.slice(MORE_PREFIX.length) : null;
}

interface PaneRouteModel {
    route: string;
    route_label: string;
    model: string;
    label: string;
}

/** The route and model the pane's agent runs on, or null on the harness's own sign-in. */
export function routeModelOf(meta: Record<string, unknown> | undefined): PaneRouteModel | null {
    const v = meta?.[ROUTE_MODEL_META_KEY] as Partial<PaneRouteModel> | null | undefined;
    return v && typeof v.route === "string" && typeof v.model === "string" && typeof v.label === "string"
        ? { route: v.route, route_label: v.route_label ?? v.route, model: v.model, label: v.label }
        : null;
}

/** A route model's row value. A route id has no colon, so the model id is whatever follows the second one. */
export const routeValue = (route: string, model: string) => `${ROUTE_PREFIX}${route}:${model}`;

/** The row value of a model picked by compacting the conversation first. */
export const compactValue = (route: string, model: string) => `${COMPACT_PREFIX}${route}:${model}`;

/** The route and model a row value names, or null for a harness model or the Back row. */
export function parseRouteValue(value: string): { route: string; model: string } | null {
    return parsePrefixed(value, ROUTE_PREFIX);
}

/** The route and model a "Compact, then switch" row value names, or null. */
export function parseCompactValue(value: string): { route: string; model: string } | null {
    return parsePrefixed(value, COMPACT_PREFIX);
}

function parsePrefixed(value: string, prefix: string): { route: string; model: string } | null {
    if (!value.startsWith(prefix)) return null;
    const rest = value.slice(prefix.length);
    const i = rest.indexOf(":");
    return i > 0 ? { route: rest.slice(0, i), model: rest.slice(i + 1) } : null;
}

const money = (usd: number) => (usd >= 1 ? `$${usd.toFixed(2)}` : `$${usd.toFixed(usd >= 0.1 ? 2 : 3)}`);
const tokens = (n: number) => (n >= 1_000_000 ? `${+(n / 1_000_000).toFixed(1)}M` : `${Math.round(n / 1000)}K`);

/** What a route model's row says under its name: the reason it cannot be picked, else its size, price and what it does. */
export function routeModelNote(m: AgentModelPanelModel, conversationTokens: number | null | undefined): string {
    if (m.unavailable) return m.unavailable;
    if (m.compact_first) return t("agentModelPanel.compactsFirst", { reason: m.compact_first });
    const abilities = [
        m.tools && t("agentModelPanel.tools"),
        m.thinking && t("agentModelPanel.thinking"),
        m.images && t("agentModelPanel.images"),
    ]
        .filter(Boolean)
        .join(", ");
    // A model that is not a free variant and costs nothing runs on a server of the person's own.
    const price = m.free
        ? t("agentModelPanel.freePrice")
        : m.price_in === 0 && m.price_out === 0
          ? t("agentModelPanel.noCharge")
          : t("agentModelPanel.price", { priceIn: money(m.price_in), priceOut: money(m.price_out) });
    const context = t("agentModelPanel.context", { tokens: tokens(m.context) });
    const line = `${context} · ${price}${abilities ? ` · ${abilities}` : ""}`;
    return !m.current && !m.free && m.reread_cost_usd != null && conversationTokens
        ? t("agentModelPanel.reread", { line, cost: money(m.reread_cost_usd), tokens: tokens(conversationTokens) })
        : line;
}

/**
 * The models a route's list shows: the first `TOP_ROUTE_MODELS` paid ones in the route's order, then all of the free ones (the
 * Free group is short and is the reason to open the list), and the model the agent is on even when it lies further down.
 */
function topRouteModels(models: ReadonlyArray<AgentModelPanelModel>): AgentModelPanelModel[] {
    const top = [...models.filter((m) => !m.free).slice(0, TOP_ROUTE_MODELS), ...models.filter((m) => m.free)];
    const current = models.find((m) => m.current);
    return current && !top.includes(current) ? [...top, current] : top;
}

/** The line above a route's free models: what the person gives up, since they cost nothing. */
export const freeGroupNote = () => t("agentModelPanel.freeGroup");

/** Under the fresh-session row for Grok Build, whose sessions on a route are kept apart from the account's. */
export const grokSessionsNote = () => t("agentModelPanel.grokSessions");

/** The route's own row at the bottom of the panel: it names the route and who pays, and says which of its models the agent is on while the list is closed. */
export function disclosureRow(route: AgentModelPanelRoute, expanded: boolean): OptionRow {
    const current = route.models.find((m) => m.current);
    const billing = route.local
        ? t("agentModelPanel.local")
        : route.key_present
          ? t("agentModelPanel.billedToKey")
          : t("agentModelPanel.keyMissing");
    return {
        section: "model",
        value: disclosureValue(route.id),
        label: route.label,
        description: current && !expanded ? `${current.label} · ${billing}` : billing,
        current: current != null && !expanded,
        disclosure: { expanded },
    };
}

/**
 * A model too small for the conversation in a harness whose compaction AgentMux can't watch: it can only be picked for a
 * fresh session, which doesn't read the conversation.
 */
function tooSmallRow(row: OptionRow, m: AgentModelPanelModel, fresh: boolean, conversationTokens: number | null | undefined): OptionRow {
    const description = fresh
        ? routeModelNote({ ...m, compact_first: null }, conversationTokens)
        : t("agentModelPanel.freshToSwitch", { reason: String(m.compact_first) });
    return { ...row, label: m.label, description, disabled: m.unavailable != null || !fresh };
}

/** The option rows of one route, as its list shows them. `compacts`: whether the harness can be compacted before a switch. */
export function routeRows(panel: AgentModelPanel, conversationTokens: number | null | undefined, compacts = true, fresh = false) {
    return panel.routes.map((route) => {
        // A server of the person's own lists what it has: all of it is shown, not the top of a catalogue.
        const shown = route.local ? route.models : topRouteModels(route.models);
        return {
            route,
            /** Where the free models start in `rows`, or -1 when the route has none: the list says so on a line above them. */
            firstFree: shown.findIndex((m) => m.free),
            rows: shown.map((m): OptionRow => {
                const row: OptionRow = {
                    section: "model",
                    value: m.compact_first ? compactValue(route.id, m.id) : routeValue(route.id, m.id),
                    label: m.compact_first ? t("agentModelPanel.compactThenSwitch", { model: m.label }) : m.label,
                    description: routeModelNote(m, conversationTokens),
                    detail: m.unavailable ?? undefined,
                    current: m.current,
                    disabled: m.unavailable != null,
                    nested: true,
                };
                return m.compact_first && !compacts ? tooSmallRow(row, m, fresh, conversationTokens) : row;
            }),
        };
    });
}

/** The Back row: where the agent was before its last change. */
export function backRow(panel: AgentModelPanel): OptionRow | null {
    const prev = panel.previous;
    if (!prev) return null;
    // Back is a switch like any other, so it is held to the same checks as that model's own row (a key
    // gone, images the model cannot read): srv's reason for the model it goes back to.
    const reason = panel.routes.find((r) => r.id === prev.route)?.models.find((m) => m.id === prev.model)?.unavailable ?? null;
    return {
        section: "model",
        value: BACK_VALUE,
        label: prev.route === "" ? t("agentModelPanel.backToHarness") : t("agentModelPanel.backTo", { name: prev.label }),
        description:
            reason ?? (prev.route === "" ? t("agentModelPanel.planModel") : t("agentModelPanel.route", { route: prev.route })),
        detail: reason ?? undefined,
        current: false,
        disabled: reason != null,
    };
}

/** What the Model section says when srv's routes could not be read, so the harness's own models alone are not taken for "no routes". */
export const readFailureNote = (reason: string) => t("agentModelPanel.readFailed", { reason });

function reasonOf(e: unknown): string {
    const text = (e instanceof Error ? e.message : String(e)).replace(/^FORBIDDEN:\s*/, "").trim();
    return text.length > 140 ? `${text.slice(0, 139)}\u2026` : text || t("agentModelPanel.noReason");
}

/** The panel's answer for the pane's agent, fetched when the panel opens, and the pick that moves the agent. */
export function createRoutePanel(props: AgentRuntimeDropupProps) {
    const [panel, setPanel] = createSignal<AgentModelPanel | null>(null);
    const [failure, setFailure] = createSignal<string | null>(null);
    // Whether the next move starts a fresh session. Off each time the panel opens (`resetFresh`): a choice for one change, not a setting.
    const [fresh, setFresh] = createSignal(false);

    const refresh = async () => {
        if (!props.blockId) return;
        try {
            setPanel(
                await RpcApi.AgentModelPanelCommand(TabRpcClient, {
                    blockid: props.blockId,
                    conversation_tokens: props.contextTokens ?? null,
                    images: props.conversationImages?.() ?? null,
                })
            );
            setFailure(null);
        } catch (e) {
            // The panel shows the harness's own models only, and says why the others are missing.
            console.warn("model panel: the routes could not be read", e);
            setPanel(null);
            setFailure(reasonOf(e));
        }
    };

    /** Moves the agent to `route`/`model` (an empty route is the harness's own sign-in). The agent restarts after its turn; with `fresh` it starts a new session on the new model instead. */
    const moveTo = async (route: string, model: string, restart: boolean, fresh = false): Promise<AgentModelSwitchResult> => {
        // srv counts the conversation's images before it moves, which reads a big transcript whole the first time: more than the default 5 s.
        const result = await RpcApi.AgentModelSwitchCommand(TabRpcClient, { blockid: props.blockId, route, model, restart, fresh, handoff: null }, { timeout: SWITCH_TIMEOUT_MS });
        await refresh();
        return result;
    };

    /** Whether srv has the agent on a route: the saved choice, which a running pane only adopts at its next launch. */
    const onSavedRoute = () => panel()?.routes.some((r) => r.models.some((m) => m.current)) ?? false;

    // Which routes' lists are open. Every route starts closed each time the panel opens: the route's row says
    // where the agent is, and the Model and Effort rows above keep their place.
    const [openRoutes, setOpenRoutes] = createSignal<ReadonlySet<string>>(new Set());
    const isExpanded = (route: string) => openRoutes().has(route);
    const setExpanded = (route: string, expanded: boolean) =>
        setOpenRoutes((cur) => {
            if (cur.has(route) === expanded) return cur;
            const next = new Set(cur);
            if (expanded) next.add(route);
            else next.delete(route);
            return next;
        });
    const collapseAll = () => setOpenRoutes(new Set<string>());
    const resetFresh = () => setFresh(false);

    return { panel, failure, refresh, moveTo, fresh, setFresh, resetFresh, onSavedRoute, isExpanded, setExpanded, collapseAll };
}
