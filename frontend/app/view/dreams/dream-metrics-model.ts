// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The numbers of Memory → Metrics (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §7a),
// read from the answer of `agent:memory:dreams_metrics`: one snapshot per agent per local day. Pure functions, so the view
// draws and the tests check without a window.

/** One agent's day, as srv keeps it (`storage/dream_snapshots.rs`). */
export interface MetricsSnapshot {
    agent_id: string;
    day: number;
    notes: number;
    bytes: number;
    est_tokens: number;
    dup_within: number;
    dup_across: number;
    stale: number;
    refused_ops: number;
    passes_applied: number;
    passes_partly: number;
    passes_refused: number;
    passes_held: number;
    passes_failed: number;
    input_tokens: number;
    output_tokens: number;
    taken_at_ms: number;
}

export interface MetricsAnswer {
    today: number;
    days: number;
    taken_at_ms: number | null;
    agents: { id: string; name: string }[];
    snapshots: MetricsSnapshot[];
}

/** The windows srv offers, in days. */
export const WINDOWS = [7, 30, 90] as const;
export type Window = (typeof WINDOWS)[number];

const COUNTS: (keyof MetricsSnapshot)[] = [
    "day", "notes", "bytes", "est_tokens", "dup_within", "dup_across", "stale", "refused_ops", "passes_applied",
    "passes_partly", "passes_refused", "passes_held", "passes_failed", "input_tokens", "output_tokens", "taken_at_ms",
];

function num(v: unknown): number {
    return typeof v === "number" && Number.isFinite(v) ? v : 0;
}

/** The answer's fields with anything missing or of the wrong kind read as zero or empty, so a newer or older srv draws. */
export function parseMetrics(raw: Record<string, unknown>): MetricsAnswer {
    const list = (v: unknown): Record<string, unknown>[] => (Array.isArray(v) ? v.filter((x): x is Record<string, unknown> => !!x && typeof x === "object") : []);
    return {
        today: num(raw.today),
        days: num(raw.days),
        taken_at_ms: typeof raw.taken_at_ms === "number" ? raw.taken_at_ms : null,
        agents: list(raw.agents).map((a) => ({ id: String(a.id ?? ""), name: String(a.name ?? a.id ?? "") })),
        snapshots: list(raw.snapshots).map((s) => {
            const snap = { agent_id: String(s.agent_id ?? "") } as MetricsSnapshot;
            for (const k of COUNTS) (snap as unknown as Record<string, number>)[k] = num(s[k]);
            return snap;
        }),
    };
}

/** What a series is drawn from. */
export type SeriesKey = "notes" | "estTokens" | "duplicates" | "stale";

/** What one agent (or the swarm) came to over the window. */
export interface MetricsRow {
    id: string;
    name: string;
    /** The newest snapshot of the window (for the swarm, the sum of each agent's newest); `null` when there is none. */
    latest: MetricsSnapshot | null;
    /** The window's passes by how they ended, the operations checks refused, and the tokens. */
    passes: { applied: number; partly: number; refused: number; held: number; failed: number; total: number };
    refusedOps: number;
    tokensIn: number;
    tokensOut: number;
    /** One value per day of the window, oldest first; `null` for a day nothing was taken (a machine that was off). */
    series: Record<SeriesKey, (number | null)[]>;
}

const SERIES: Record<SeriesKey, (s: MetricsSnapshot) => number> = {
    notes: (s) => s.notes,
    estTokens: (s) => s.est_tokens,
    duplicates: (s) => s.dup_within + s.dup_across,
    stale: (s) => s.stale,
};

function sum(snaps: readonly MetricsSnapshot[]): MetricsSnapshot {
    const total = { agent_id: "" } as MetricsSnapshot;
    for (const k of COUNTS) (total as unknown as Record<string, number>)[k] = snaps.reduce((n, s) => n + s[k as "notes"], 0);
    total.day = Math.max(0, ...snaps.map((s) => s.day));
    total.taken_at_ms = Math.max(0, ...snaps.map((s) => s.taken_at_ms));
    return total;
}

function rowOf(id: string, name: string, snaps: readonly MetricsSnapshot[], a: MetricsAnswer): MetricsRow {
    const first = a.today - a.days + 1;
    const byDay = new Map<number, MetricsSnapshot[]>();
    for (const s of snaps) byDay.set(s.day, [...(byDay.get(s.day) ?? []), s]);
    const series = {} as Record<SeriesKey, (number | null)[]>;
    for (const key of Object.keys(SERIES) as SeriesKey[]) {
        series[key] = Array.from({ length: a.days }, (_, i) => {
            const day = byDay.get(first + i);
            return day ? SERIES[key](sum(day)) : null;
        });
    }
    const agents = [...new Set(snaps.map((s) => s.agent_id))];
    const newest = agents.map((ag) => snaps.filter((s) => s.agent_id === ag).reduce((m, s) => (s.day >= m.day ? s : m)));
    const all = sum(snaps);
    const ended = all.passes_applied + all.passes_partly + all.passes_refused + all.passes_held + all.passes_failed;
    return {
        id,
        name,
        latest: newest.length ? sum(newest) : null,
        passes: { applied: all.passes_applied, partly: all.passes_partly, refused: all.passes_refused, held: all.passes_held, failed: all.passes_failed, total: ended },
        refusedOps: all.refused_ops,
        tokensIn: all.input_tokens,
        tokensOut: all.output_tokens,
        series,
    };
}

/** The swarm's row and one per agent that has a snapshot in the window, by name. */
export function rowsOf(a: MetricsAnswer): { swarm: MetricsRow; agents: MetricsRow[] } {
    const names = new Map(a.agents.map((x) => [x.id, x.name]));
    const ids = [...new Set(a.snapshots.map((s) => s.agent_id))];
    const agents = ids
        .map((id) => rowOf(id, names.get(id) ?? id, a.snapshots.filter((s) => s.agent_id === id), a))
        .sort((x, y) => x.name.localeCompare(y.name));
    return { swarm: rowOf("", "", a.snapshots, a), agents };
}

export type SortKey = "name" | "notes" | "estTokens" | "duplicates" | "stale" | "refusedOps" | "passes" | "tokens";
export type SortDir = "asc" | "desc";

/** What a column sorts by. */
export function sortValue(r: MetricsRow, key: Exclude<SortKey, "name">): number {
    const l = r.latest;
    switch (key) {
        case "notes": return l?.notes ?? 0;
        case "estTokens": return l?.est_tokens ?? 0;
        case "duplicates": return (l?.dup_within ?? 0) + (l?.dup_across ?? 0);
        case "stale": return l?.stale ?? 0;
        case "refusedOps": return r.refusedOps;
        case "passes": return r.passes.total;
        case "tokens": return r.tokensIn + r.tokensOut;
    }
}

/** The rows in the order of a column; equal rows keep their name order. */
export function sortRows(rows: readonly MetricsRow[], key: SortKey, dir: SortDir): MetricsRow[] {
    const sign = dir === "asc" ? 1 : -1;
    return [...rows].sort((x, y) => {
        const by = key === "name" ? x.name.localeCompare(y.name) : sortValue(x, key) - sortValue(y, key);
        return by * sign || x.name.localeCompare(y.name);
    });
}

/**
 * The path of a sparkline in a `w` by `h` box: one point per day, oldest left, scaled to the series' own range (a flat
 * series sits in the middle). A day with no value breaks the line, so a gap shows as a gap.
 */
export function sparkPath(series: readonly (number | null)[], w: number, h: number): string {
    const values = series.filter((v): v is number => v !== null);
    if (values.length === 0) return "";
    const lo = Math.min(...values);
    const hi = Math.max(...values);
    const step = series.length > 1 ? w / (series.length - 1) : 0;
    const y = (v: number) => (hi === lo ? h / 2 : h - ((v - lo) / (hi - lo)) * h);
    const round = (n: number) => Math.round(n * 10) / 10;
    let d = "";
    let pen = false;
    series.forEach((v, i) => {
        if (v === null) {
            pen = false;
            return;
        }
        d += `${pen ? "L" : "M"}${round(i * step)} ${round(y(v))}`;
        pen = true;
    });
    return d;
}

/** A size in bytes as B, KB or MB. */
export function bytesText(n: number): string {
    if (n < 1024) return `${n} B`;
    if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
    return `${(n / (1024 * 1024)).toFixed(1)} MB`;
}

/** A count in thousands (`12.3k`) once it passes 9,999, and in millions (`3.0M`) from a million. */
export function countText(n: number): string {
    if (n >= 999_950) return `${(n / 1_000_000).toFixed(1)}M`;
    return n >= 10_000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}

export function isWindow(v: number): v is Window {
    return (WINDOWS as readonly number[]).includes(v);
}
