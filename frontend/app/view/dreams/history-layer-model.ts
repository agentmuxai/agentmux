// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The numbers and rows of Memory → History (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md §5.7), read
// from the answer of `agent:memory:history_layer`. Pure functions, so the view draws and the tests check without a window.

export interface HistoryTopic {
    id: string;
    name: string;
    description: string;
    last_seen_ms: number;
    /** The current entries filed under it. */
    entries: number;
}

export interface HistoryEntry {
    id: string;
    topic_id: string;
    kind: string;
    text: string;
    /** The link: the session, and the first and last message position the entry stands on. */
    session_id: string;
    first_pos: number;
    last_pos: number;
    /** What the person or the agent said, word for word, which srv checked before the entry was kept. */
    quote: string;
    pass_id: string;
    created_at_ms: number;
}

export interface HistoryPass {
    pass_id: string;
    at_ms: number;
    chunks: number;
    done: number;
    failed: number;
    held: number;
    entries: number;
    dropped: number;
    input_tokens: number;
    output_tokens: number;
    sessions: string[];
    /** Every entry version this pass wrote is marked undone, so Undo is no longer offered. */
    undone: boolean;
}

export interface HistoryAnswer {
    agent: { id: string; name: string };
    /** The person turned history dreaming on. */
    history_on: boolean;
    /** The person turned lessons on: the history dream may propose lessons for the memory notes. */
    lessons_on: boolean;
    dreams_on: boolean;
    /** The private cloud route can be called. */
    route_ready: boolean;
    topics: HistoryTopic[];
    entries: HistoryEntry[];
    entries_total: number;
    passes: HistoryPass[];
}

/** The kinds of entry, in the order the view lists them, with the words that name them. */
const KINDS: { id: string; labelKey: string }[] = [
    { id: "decision", labelKey: "memory.history.kind.decision" },
    { id: "outcome", labelKey: "memory.history.kind.outcome" },
    { id: "open_question", labelKey: "memory.history.kind.openQuestion" },
    { id: "fact", labelKey: "memory.history.kind.fact" },
];

export function kindLabelKey(kind: string): string {
    return KINDS.find((k) => k.id === kind)?.labelKey ?? "memory.history.kind.other";
}

function num(v: unknown): number {
    return typeof v === "number" && Number.isFinite(v) ? v : 0;
}

function list(v: unknown): Record<string, unknown>[] {
    return Array.isArray(v) ? v.filter((x): x is Record<string, unknown> => !!x && typeof x === "object") : [];
}

/** The answer's fields with anything missing or of the wrong kind read as zero, false or empty, so a newer or older srv draws. */
export function parseLayer(raw: Record<string, unknown>): HistoryAnswer {
    const agent = (raw.agent && typeof raw.agent === "object" ? raw.agent : {}) as Record<string, unknown>;
    return {
        agent: { id: String(agent.id ?? ""), name: String(agent.name ?? agent.id ?? "") },
        history_on: raw.history_on === true,
        lessons_on: raw.lessons_on === true,
        dreams_on: raw.dreams_on === true,
        route_ready: raw.route_ready === true,
        topics: list(raw.topics).map((t) => ({
            id: String(t.id ?? ""),
            name: String(t.name ?? ""),
            description: String(t.description ?? ""),
            last_seen_ms: num(t.last_seen_ms),
            entries: num(t.entries),
        })),
        entries: list(raw.entries).map((e) => ({
            id: String(e.id ?? ""),
            topic_id: String(e.topic_id ?? ""),
            kind: String(e.kind ?? ""),
            text: String(e.text ?? ""),
            session_id: String(e.session_id ?? ""),
            first_pos: num(e.first_pos),
            last_pos: num(e.last_pos),
            quote: String(e.quote ?? ""),
            pass_id: String(e.pass_id ?? ""),
            created_at_ms: num(e.created_at_ms),
        })),
        entries_total: num(raw.entries_total),
        passes: list(raw.passes).map((p) => ({
            pass_id: String(p.pass_id ?? ""),
            at_ms: num(p.at_ms),
            chunks: num(p.chunks),
            done: num(p.done),
            failed: num(p.failed),
            held: num(p.held),
            entries: num(p.entries),
            dropped: num(p.dropped),
            input_tokens: num(p.input_tokens),
            output_tokens: num(p.output_tokens),
            sessions: Array.isArray(p.sessions) ? p.sessions.map(String) : [],
            undone: p.undone === true,
        })),
    };
}

/** What stops history dreaming from running, in the order the person can fix it: Dreams off, then no private cloud route. */
type Blocker = "dreams" | "route";

export function blockerOf(a: HistoryAnswer): Blocker | null {
    if (!a.dreams_on) return "dreams";
    if (!a.route_ready) return "route";
    return null;
}

/** The entries of one topic (`null`: all), newest first as srv sent them. */
export function entriesOf(a: HistoryAnswer, topicId: string | null): HistoryEntry[] {
    return topicId ? a.entries.filter((e) => e.topic_id === topicId) : a.entries;
}

/** The messages an entry stands on, numbered from 1 for the person: one number when the range is one message. */
export function rangeText(e: Pick<HistoryEntry, "first_pos" | "last_pos">): string {
    const first = e.first_pos + 1;
    const last = e.last_pos + 1;
    return last > first ? `${first}–${last}` : String(first);
}

/** A topic's name by id, for the line under an entry. An entry whose topic is gone shows no topic. */
export function topicName(a: HistoryAnswer, id: string): string {
    return a.topics.find((t) => t.id === id)?.name ?? "";
}
