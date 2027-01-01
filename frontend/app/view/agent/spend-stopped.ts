// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What an agent on a model route has spent today against its daily cap, as srv writes it to the pane's block meta
 * (`crates/srv/src/server/spend_watch.rs`, docs/specs/SPEC_ROUTE_AGENT_BRAKES_2026_11_10.md section 3):
 *
 * - `agent:spend_today`: the figure the chips show, `{day, spent, cap}`, with `partial: true` when some of the day could
 *   not be counted (`spend_watch_dsh.rs`), so the figure is the least it can be.
 * - `agent:spend_warning`: from 80% of the cap, a line above the composer.
 * - `agent:context_warning`: the context stayed far over its compaction budget after srv sent `/compact` twice; the same
 *   line, until the context is back under (`crates/srv/src/server/compact_backstop.rs`).
 * - `agent:spend_stopped`: the cap is used and the gateway refuses the agent's requests; the card offers Raise, Reset
 *   today and Dismiss. A DeepSeek Harness agent's requests don't pass the gateway ([`refusesNothing`]): nothing refuses
 *   them, and its day, read from the harness's logs, can't be reset.
 */

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { createSignal, onCleanup, type Accessor } from "solid-js";

export const SPEND_TODAY_META_KEY = "agent:spend_today";
export const SPEND_WARNING_META_KEY = "agent:spend_warning";
export const SPEND_STOPPED_META_KEY = "agent:spend_stopped";
export const CONTEXT_WARNING_META_KEY = "agent:context_warning";
/** Set by the window when the card is dismissed: the `at` of the stop it was dismissed for. The stop itself stays. */
export const SPEND_DISMISSED_META_KEY = "agent:spend_stopped_dismissed";

const DAY_MS = 86_400_000;

export type SpendScope = "agent" | "route";

/**
 * Whether nothing can refuse the requests, by the card's route or the pane's provider: the DeepSeek Harness calls its
 * vendor itself, and srv files its day under its own name (`dsh_spend::ROUTE`). Every other agent with a cap goes
 * through the gateway.
 */
export const refusesNothing = (routeOrProvider: unknown): boolean => routeOrProvider === "dsh";

export interface SpendCard {
    /** When srv wrote it, in ms. */
    at: number;
    /** Whose cap was reached: the agent's own, or its route's. */
    scope: SpendScope;
    cap: number;
    spent: number;
    route: string;
    /** "OpenRouter (DeepSeek V4.1 Flash)". */
    place: string;
    /** Set on the context warning, which is not about the spend: the context's size in tokens. */
    context?: number;
}

interface SpendToday {
    spent: number;
    /** Null when the agent has no cap. */
    cap: number | null;
    /** Some of the day could not be counted: the real figure may be higher. */
    partial?: boolean;
}

const num = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);
const str = (v: unknown): string => (typeof v === "string" ? v : "");

function readCard(raw: unknown): SpendCard | null {
    if (raw == null || typeof raw !== "object") return null;
    const r = raw as Record<string, unknown>;
    const cap = num(r.cap);
    const spent = num(r.spent);
    if (cap == null || spent == null) return null;
    return { at: num(r.at) ?? 0, scope: r.scope === "route" ? "route" : "agent", cap, spent, route: str(r.route), place: str(r.place) };
}

/** Whether a card was written on an earlier UTC day than `now`'s: the gateway's day has turned since, so it no longer holds. */
const fromEarlierDay = (card: SpendCard, now: number): boolean => card.at > 0 && Math.floor(card.at / DAY_MS) < Math.floor(now / DAY_MS);

/** The pane's stop card, or null (absent, not the shape srv writes, from an earlier UTC day, or dismissed for this stop). */
export function readSpendStopped(meta: Record<string, unknown> | null | undefined, now: number = Date.now()): SpendCard | null {
    const card = readCard(meta?.[SPEND_STOPPED_META_KEY]);
    if (!card || fromEarlierDay(card, now)) return null;
    return num(meta?.[SPEND_DISMISSED_META_KEY]) === card.at ? null : card;
}

/** The context warning as a card, or null (absent or not the shape srv writes). It stands until srv takes it off, not for the UTC day. */
function readContextWarning(raw: unknown): SpendCard | null {
    if (raw == null || typeof raw !== "object") return null;
    const r = raw as Record<string, unknown>;
    const context = num(r.context);
    return context == null ? null : { at: num(r.at) ?? 0, scope: "agent", cap: 0, spent: 0, route: "", place: "", context };
}

/** The warning line, or null (absent, from an earlier UTC day, or the stop shows instead): the 80% one, else the context one. */
export function readSpendWarning(meta: Record<string, unknown> | null | undefined, now: number = Date.now()): SpendCard | null {
    const stop = readCard(meta?.[SPEND_STOPPED_META_KEY]);
    if (stop && !fromEarlierDay(stop, now)) return null;
    const card = readCard(meta?.[SPEND_WARNING_META_KEY]);
    if (card && !fromEarlierDay(card, now)) return card;
    return readContextWarning(meta?.[CONTEXT_WARNING_META_KEY]);
}

/** The UTC day number, read again just after each UTC midnight, so a card read against it expires without another event. */
function createUtcDay(): Accessor<number> {
    const today = () => Math.floor(Date.now() / DAY_MS);
    const [day, setDay] = createSignal(today());
    let timer: ReturnType<typeof setTimeout> | undefined;
    const arm = () => {
        timer = setTimeout(() => {
            setDay(today());
            arm();
        }, DAY_MS - (Date.now() % DAY_MS) + 1000);
    };
    arm();
    onCleanup(() => clearTimeout(timer));
    return day;
}

/** The pane's stop card and warning, each gone once its UTC day is over without waiting for another event from srv. */
export function createSpendCards(meta: Accessor<Record<string, unknown> | null | undefined>) {
    const day = createUtcDay();
    return {
        stopped: () => {
            day();
            return readSpendStopped(meta());
        },
        warning: () => {
            day();
            return readSpendWarning(meta());
        },
    };
}

/** Today's figure for the chips, or null when none was written or it is from an earlier UTC day. */
export function readSpendToday(meta: Record<string, unknown> | null | undefined, now: number = Date.now()): SpendToday | null {
    const raw = meta?.[SPEND_TODAY_META_KEY];
    if (raw == null || typeof raw !== "object") return null;
    const r = raw as Record<string, unknown>;
    const spent = num(r.spent);
    if (spent == null || num(r.day) !== Math.floor(now / DAY_MS)) return null;
    return { spent, cap: num(r.cap), ...(r.partial === true ? { partial: true } : {}) };
}

const usd = (n: number): string => (Number.isInteger(n) ? `$${n}` : `$${n.toFixed(2)}`);

/** "$4.20 of $20 today", or "$4.20 today" for an agent with no cap. */
export function spendChipText(today: SpendToday): string {
    const figure = today.cap == null ? `${usd(today.spent)} today` : `${usd(today.spent)} of ${usd(today.cap)} today`;
    return today.partial ? t("agentSpend.chip.atLeast", { figure }) : figure;
}

/** The chip's tone: warn from 80% of the cap, error at the cap. */
export function spendChipTone(today: SpendToday): "neutral" | "warn" | "error" {
    const short = today.partial ? "warn" : "neutral";
    if (today.cap == null || today.cap <= 0) return short;
    const used = today.spent / today.cap;
    return used >= 1 ? "error" : used >= 0.8 ? "warn" : short;
}

/**
 * What the chip's tooltip says. `outOfCredits`: the route's balance stopped the agent, not its cap (#47477).
 * `editable`: a click on the chip opens the Spend cap panel.
 */
export function spendChipTitle(today: SpendToday, outOfCredits = false, editable = false, unrefused = false): string {
    if (outOfCredits) {
        return `What this agent has used through its model route today (UTC). It is stopped because the route has no credits left, not by a cap: add credits to the route's key in the provider's account.`;
    }
    const used = unrefused
        ? "What this agent has used today (UTC), counted from the DeepSeek Harness's session logs."
        : "What this agent has used today (UTC) through AgentMux's model gateway, on a model route or an API key.";
    const change = editable ? " Click to change its cap." : "";
    if (today.partial) return `${t("agentSpend.chip.partialTitle")}${change}`;
    if (today.cap == null) return `${used} It has no daily cap.${change}`;
    const atCap = unrefused
        ? "at the cap a running turn is interrupted, but AgentMux can't refuse the harness's requests."
        : "the gateway stops its requests at the cap, and its leader or you can raise it.";
    return `${used} Its daily cap is ${usd(today.cap)}: ${atCap}${change}`;
}

/** The card's title: "Stopped: this agent used $20 of its $20 today." */
export function spendStoppedText(card: SpendCard): string {
    return card.scope === "route"
        ? `Stopped: the cap for ${card.place || "this model route"} is used today (${usd(card.spent)} of ${usd(card.cap)}).`
        : `Stopped: this agent used ${usd(card.spent)} of its ${usd(card.cap)} today.`;
}

/** The 80% line. */
export function spendWarningText(card: SpendCard): string {
    if (card.context != null) return `Context is ${Math.round(card.context / 1000)}K; compaction did not run.`;
    const atCap = refusesNothing(card.route) ? "at the cap a running turn is interrupted, but new ones still run" : "the agent stops at its cap";
    return `${usd(card.spent)} of ${usd(card.cap)} used today: ${atCap}.`;
}

/** What Raise offers: double the cap, at least $5 more. */
export function raisedCap(cap: number): number {
    return Math.ceil(Math.max(cap * 2, cap + 5));
}

/** Sets the agent's daily cap (null: no cap). Rejects with srv's reason. */
export async function setSpendCap(blockId: string, cap: number | null): Promise<void> {
    await RpcApi.AgentSpendCommand(TabRpcClient, { blockid: blockId, agent: null, action: "set", cap_usd: cap });
}

/** Zeroes today's figure. Rejects with srv's reason. */
export async function resetSpendToday(blockId: string): Promise<void> {
    await RpcApi.AgentSpendCommand(TabRpcClient, { blockid: blockId, agent: null, action: "reset", cap_usd: null });
}
