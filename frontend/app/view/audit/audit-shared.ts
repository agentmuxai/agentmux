// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the Audit pane asks `audit.query` for, and how it words the answer. The query itself, its paging and
// its filters are srv's (crates/srv-core/src/backend/audit_query.rs).

import type { AuditCost } from "@/types/rpc/AuditCost";
import type { AuditEnd } from "@/types/rpc/AuditEnd";
import type { AuditEntry } from "@/types/rpc/AuditEntry";
import type { AuditHistoryLink } from "@/types/rpc/AuditHistoryLink";
import type { AuditQueryReq } from "@/types/rpc/AuditQueryReq";
import type { AuditQueryResult } from "@/types/rpc/AuditQueryResult";
import type { AuditTotals } from "@/types/rpc/AuditTotals";
import { t } from "@/app/i18n/i18n";

const AUDIT_PAGE = 50;

/** Pane meta naming the agent the Audit is filtered to (the Swarm's "Audit for this agent" sets it). */
export const AUDIT_AGENT_META_KEY = "audit:agent";
/** The sound the status bar's "last sound" asks the Audit to show the row of (audit-sound.ts `encodeSoundRef`). */
export const AUDIT_SOUND_META_KEY = "audit:sound";
/** The message the Messages panel asks the Audit to show the row of (audit-message.ts `encodeMessageRef`). */
export const AUDIT_MESSAGE_META_KEY = "audit:message";

/** The kinds the query knows, in the order the chips show them. */
export const KIND_CHIPS: { kind: string; label: string; single: string }[] = [
    { kind: "jekt", label: "Jekts", single: "Jekt" },
    { kind: "action", get label() { return t("auditShared.kinds.action"); }, get single() { return t("auditShared.kind.action"); } },
    { kind: "registry", get label() { return t("auditShared.kinds.registry"); }, get single() { return t("auditShared.kind.registry"); } },
    { kind: "agent_start", get label() { return t("auditShared.kinds.start"); }, get single() { return t("auditShared.kind.start"); } },
    { kind: "agent_end", get label() { return t("auditShared.kinds.end"); }, get single() { return t("auditShared.kind.end"); } },
    { kind: "tool", get label() { return t("auditShared.kinds.tool"); }, get single() { return t("auditShared.kind.tool"); } },
    { kind: "turn", get label() { return t("auditShared.kinds.turn"); }, get single() { return t("auditShared.kind.turn"); } },
    { kind: "thought", get label() { return t("auditShared.kinds.thought"); }, get single() { return t("auditShared.kind.thought"); } },
];

/** What the list shows until a chip is changed: everything but the bulk (tool calls and thoughts). */
export const DEFAULT_KINDS: readonly string[] = ["jekt", "action", "registry", "agent_start", "agent_end"];

export type AuditRange = "all" | "1h" | "24h" | "7d";

export const RANGES: { value: AuditRange; label: string; ms: number }[] = [
    { value: "all", get label() { return t("auditShared.range.all"); }, ms: 0 },
    { value: "1h", get label() { return t("tower.memory.col.lastHour"); }, ms: 60 * 60 * 1000 },
    { value: "24h", get label() { return t("auditShared.range.day"); }, ms: 24 * 60 * 60 * 1000 },
    { value: "7d", get label() { return t("auditShared.range.week"); }, ms: 7 * 24 * 60 * 60 * 1000 },
];

/**
 * A relative range's start is rounded down to the minute: srv files the totals it keeps under the filter,
 * start included, so a start that moved on every poll would rescan the audit file each time.
 */
const RANGE_STEP_MS = 60_000;

/** Where the entries come from: this channel's, every channel on this computer's, or those of the paired computers too. */
export type AuditScope = "channel" | "machine" | "lan";

export const SCOPES: { value: AuditScope; label: string }[] = [
    { value: "channel", get label() { return t("auditShared.scope.channel"); } },
    { value: "machine", get label() { return t("auditShared.scope.machine"); } },
    { value: "lan", get label() { return t("statusBar.hostPanel.lan"); } },
];

/** The scopes whose other channels and computers are asked, not pushed: the list looks again every few seconds. */
export const isAsked = (scope: AuditScope) => scope !== "channel";

export interface AuditFilter {
    agent: string;
    kinds: ReadonlySet<string>;
    range: AuditRange;
    text: string;
    scope: AuditScope;
}

/** What the Audit shows until the filter is changed: this channel's entries, everything but the bulk. */
export const emptyFilter = (agent = ""): AuditFilter => ({ agent, kinds: new Set(DEFAULT_KINDS), range: "all", text: "", scope: "channel" });

/** The kinds as the query takes them: left out when they are the defaults, which are srv's too. */
export function requestKinds(kinds: ReadonlySet<string>): string[] | undefined {
    const same = kinds.size === DEFAULT_KINDS.length && DEFAULT_KINDS.every((k) => kinds.has(k));
    return kinds.size === 0 || same ? undefined : KIND_CHIPS.map((c) => c.kind).filter((k) => kinds.has(k));
}

export function buildRequest(filter: AuditFilter, now: number, cursor?: string, totals = false): AuditQueryReq {
    const span = RANGES.find((r) => r.value === filter.range)?.ms ?? 0;
    const agent = filter.agent.trim();
    const text = filter.text.trim();
    return {
        limit: AUDIT_PAGE,
        ...(requestKinds(filter.kinds) ? { kinds: requestKinds(filter.kinds) } : {}),
        ...(agent ? { agent_id: agent } : {}),
        ...(text ? { text } : {}),
        scope: filter.scope,
        ...(span ? { since_ms: Math.floor((now - span) / RANGE_STEP_MS) * RANGE_STEP_MS } : {}),
        ...(cursor ? { cursor } : {}),
        ...(totals ? { totals: true } : {}),
    };
}

/**
 * The entries of a newest page: this channel's, the rows the other channels on this computer keep in their own files
 * (`other_channels`) and the paired computers' (`peers`), newest first. Those are one page each and are not paged
 * further, so when this channel has older pages to come, the ones older than this page's last entry are left out:
 * they would sit above entries the next page adds.
 */
export function pageEntries(res: AuditQueryResult): AuditEntry[] {
    const others = [...(res.other_channels ?? []).flatMap((c) => c.entries), ...(res.peers ?? []).flatMap((p) => p.entries)];
    if (others.length === 0) return res.entries;
    const floor = res.next_cursor && res.entries.length > 0 ? res.entries[res.entries.length - 1].ts_ms : 0;
    return [...res.entries, ...others.filter((e) => e.ts_ms >= floor)].sort((a, b) => b.ts_ms - a.ts_ms);
}

/** The entries that came from one channel, in the order of the list. */
interface AuditSection {
    key: string;
    /** "host · channel · version", as far as the entries say. */
    label: string;
    entries: AuditEntry[];
}

/**
 * The list cut into one section per channel that wrote its entries, in the order each first appears (the newest
 * first). An entry that names no channel is `own`'s (the channel that answered). An entry from a paired computer
 * (`peerHosts`) is in a section of that computer's channel. Within a section the order is the list's, so paging in
 * older entries adds to the sections, not to a new list.
 */
export function sectionsOf(entries: readonly AuditEntry[], own: string | undefined, peerHosts?: ReadonlySet<string>): AuditSection[] {
    const sections = new Map<string, AuditSection & { channel: string }>();
    for (const entry of entries) {
        const channel = entry.provenance?.channel ?? own ?? "";
        const host = entry.provenance?.host;
        // A paired computer's channel is its own section: two computers on one channel are two sections.
        const key = host && peerHosts?.has(host) ? `${host}/${channel}` : channel;
        let section = sections.get(key);
        if (!section) sections.set(key, (section = { key, channel, label: "", entries: [] }));
        section.entries.push(entry);
    }
    return [...sections.values()].map(({ channel, ...s }) => ({ ...s, label: sectionLabel(s, channel) }));
}

function sectionLabel(section: AuditSection, channel: string): string {
    const named = (field: "host" | "version") => section.entries.find((e) => e.provenance?.[field])?.provenance?.[field];
    // A channel with no name (a dev home) is left out; "this channel" is only for a section that says nothing at all.
    return [named("host"), channel, named("version")].filter(Boolean).join(" · ") || t("auditShared.thisChannel");
}

/** How many entries of `fresh` (the newest page) the list shown does not hold. */
export function countNew(shown: readonly AuditEntry[], fresh: readonly AuditEntry[]): number {
    const seen = new Set(shown.map((e) => e.id));
    return fresh.filter((e) => !seen.has(e.id)).length;
}

/**
 * `next` with the object of `previous` kept for every row that did not change, so a list that is read again
 * every few moments redraws only the rows that are new or different.
 */
export function reuseRows(previous: readonly AuditEntry[], next: readonly AuditEntry[]): AuditEntry[] {
    const before = new Map(previous.map((e) => [e.id, e]));
    return next.map((e) => {
        const old = before.get(e.id);
        return old && JSON.stringify(old) === JSON.stringify(e) ? old : e;
    });
}

/** The pill that jumps to the newest entries: a full page of them is "at least", since the rest is not asked for. */
export function newPillLabel(count: number): string {
    return count >= AUDIT_PAGE ? t("auditShared.newAtLeast", { n: String(AUDIT_PAGE) }) : t("auditShared.new", { n: String(count) });
}

/** A row's failure shows in its colour; srv words a failed jekt or action as "failed" in the summary. */
export const isFailure = (entry: AuditEntry): boolean => entry.kind !== "registry" && /\bfailed\b/.test(entry.summary);

export function formatTokens(n: number): string {
    if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
    if (n >= 10_000) return `${Math.round(n / 1000)}k`;
    if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
    return String(n);
}

/** Why a turn that cost something shows no dollars; nothing for a reason this page does not know. */
function whyNoDollars(cost: AuditCost): string {
    if (cost.usd_missing === "after_resume") return ` · ${t("auditShared.usdMissing.afterResume")}`;
    if (cost.usd_missing === "older_row") return ` · ${t("auditShared.usdMissing.olderRow")}`;
    if (cost.usd_missing === "no_price") return ` · ${t("auditShared.usdMissing.noPrice")}`;
    return "";
}

/** "~120 tokens" for an estimate, "120 tokens" for what a provider reported. */
export function costLabel(cost: AuditCost): string {
    const tokens = cost.input + cost.cache_read + cost.output;
    const approx = cost.basis === "estimated" ? "~" : "";
    const usd = cost.usd !== undefined ? ` · ${approx}$${cost.usd.toFixed(cost.usd < 0.01 ? 4 : 2)}` : whyNoDollars(cost);
    return `${t("auditShared.tokens", { tokens: `${approx}${formatTokens(tokens)}` })}${usd}`;
}

export function totalsLabel(totals: AuditTotals): string {
    const approx = totals.estimated ? "~" : "";
    const tokens = totals.input + totals.cache_read + totals.output;
    const usd = totals.usd !== undefined ? ` · ${approx}$${totals.usd.toFixed(2)}` : "";
    const entries = t("auditShared.entries", { count: totals.entries, n: String(totals.entries) });
    return `${entries} · ${t("auditShared.tokens", { tokens: `${approx}${formatTokens(tokens)}` })}${usd}`;
}

/** One button on a row: opens an agent's history at the entry, reveals its live pane, or opens the Kanban task it was
 *  working on or that task's PR (`href`, which the app's link opener takes). */
export type AuditLinkItem =
    | { key: string; label: string; kind: "history"; link: AuditHistoryLink }
    | { key: string; label: string; kind: "pane"; blockId: string }
    | { key: string; label: string; kind: "task"; href: string }
    | { key: string; label: string; kind: "pr"; href: string };

/** "#9" for a PR's URL (`.../pull/9`), "" when it doesn't end in a number. */
export function prNumber(url: string): string {
    const n = /\/pull\/(\d+)\/?(?:[?#].*)?$/.exec(url)?.[1];
    return n ? `#${n}` : "";
}

function linksOf(end: Pick<AuditEnd, "links">, key: string, who: string): AuditLinkItem[] {
    const items: AuditLinkItem[] = [];
    if (end.links.history) {
        items.push({ key: `${key}-history`, label: who ? t("auditShared.link.whoHistory", { who }) : t("auditShared.link.history"), kind: "history", link: end.links.history });
    }
    if (end.links.pane) {
        items.push({ key: `${key}-pane`, label: who ? t("auditShared.link.whoPane", { who }) : t("auditShared.link.pane"), kind: "pane", blockId: end.links.pane.block_id });
    }
    const task = end.links.task;
    // The task link opens the Kanban's default board by number; a task on another board has no such link.
    if (task && task.task_ref.startsWith("#")) {
        const ref = task.task_ref;
        items.push({ key: `${key}-task`, label: who ? t("auditShared.link.whoTask", { who, ref }) : t("auditShared.link.task", { ref }), kind: "task", href: `agentmux://task/${task.num}` });
        if (task.pr_url) {
            const number = prNumber(task.pr_url);
            items.push({ key: `${key}-pr`, label: (who ? t("auditShared.link.whoPr", { who, number }) : t("auditShared.link.pr", { number })).trim(), kind: "pr", href: task.pr_url });
        }
    }
    return items;
}

/**
 * The buttons a row has, only those that can work. A jekt names both ends; an action has its actor's links and its
 * target's; every other kind has its own agent's.
 */
export function entryLinks(entry: AuditEntry): AuditLinkItem[] {
    if (entry.kind === "jekt") {
        return [...(entry.from ? linksOf(entry.from, "from", t("auditShared.who.sender")) : []), ...(entry.to ? linksOf(entry.to, "to", t("auditShared.who.receiver")) : [])];
    }
    if (entry.kind === "action") {
        return [...linksOf(entry, "actor", t("auditShared.who.actor")), ...(entry.to ? linksOf(entry.to, "target", t("auditShared.who.target")) : [])];
    }
    return linksOf(entry, "own", "");
}

/** What the "not recorded" answer says, for the kinds the query has no entries for yet. */
export function notRecordedNote(kinds: string[]): string {
    const names = kinds.map((k) => KIND_CHIPS.find((c) => c.kind === k)?.label.toLowerCase() ?? k);
    return t("auditShared.notRecorded", { names: names.join(t("auditShared.listAnd")) });
}
