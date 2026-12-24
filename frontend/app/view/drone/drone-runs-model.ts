// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Runs section's state: the unified run history and next-run strip from `runs.list`, refreshed
// while the section is shown (poll + change events, as the old Jobs manager did). Pause-all and a
// trigger's Run now act at once through jobs.act; everything else is read-only.

import { createSignal, type Accessor } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { DroneRun } from "@/types/rpc/DroneRun";
import type { DroppedEvents } from "@/types/rpc/DroppedEvents";
import type { JobFlag } from "@/types/rpc/JobFlag";
import type { NextRunEntry } from "@/types/rpc/NextRunEntry";
import type { RunRow } from "@/types/rpc/RunRow";

const POLL_MS = 15_000;
const DEBOUNCE_MS = 200;
const PAGE = 50;
/** How many older pages one refresh may fetch to bridge a gap to the rows already loaded. */
const BRIDGE_PAGES = 10;

export interface RunsFilters {
    droneId: string;
    source: string;
    result: string;
}

/** A refusal says why. A request that got no answer (an "EC-" code) keeps the plain line. */
export function refusalText(error: unknown): string {
    const why = error instanceof Error ? error.message : "";
    return why && !why.startsWith("EC-") ? why : t("drone.when.actFailed");
}

/** The answers `resolvedronerun` takes. */
export type RunAnswer = "run_again" | "skip" | "cancel";

export class DroneRunsModel {
    readonly nextRuns: Accessor<NextRunEntry[]>;
    readonly runs: Accessor<RunRow[]>;
    readonly hasMore: Accessor<boolean>;
    readonly pausedAll: Accessor<JobFlag | null>;
    readonly dropped: Accessor<DroppedEvents[]>;
    readonly nowMs: Accessor<number>;
    readonly error: Accessor<string | null>;
    readonly filters: Accessor<RunsFilters>;
    readonly selectedId: Accessor<string | null>;
    readonly selectedRow: Accessor<RunRow | null>;
    readonly steps: Accessor<DroneRun | null>;
    readonly busyKey: Accessor<string>;
    private readonly setNextRuns: (v: NextRunEntry[]) => void;
    private readonly setRuns: (v: RunRow[]) => void;
    private readonly setHasMore: (v: boolean) => void;
    private readonly setPausedAll: (v: JobFlag | null) => void;
    private readonly setDropped: (v: DroppedEvents[]) => void;
    private readonly setNowMs: (v: number) => void;
    private readonly setError: (v: string | null) => void;
    private readonly setFilters: (v: RunsFilters) => void;
    private readonly setSelectedId: (v: string | null) => void;
    private readonly setSelectedRow: (v: RunRow | null) => void;
    private readonly setSteps: (v: DroneRun | null) => void;
    private readonly setBusyKey: (v: string) => void;
    private readonly onFailing: ((n: number) => void) | undefined;
    private unsubs: Array<() => void> = [];
    private poll: ReturnType<typeof setInterval> | null = null;
    private debounce: ReturnType<typeof setTimeout> | null = null;
    private tail: Promise<void> = Promise.resolve();
    private refreshRunning = false;
    private refreshWanted = false;
    private filterGen = 0;
    /** True while the selection is a deep-link hit that was never in the loaded history (see select). */
    private selectionOutOfPage = false;

    constructor(onFailing?: (n: number) => void) {
        const sig = <T,>(init: T) => createSignal<T>(init);
        const [nextRuns, setNextRuns] = sig<NextRunEntry[]>([]);
        const [runs, setRuns] = sig<RunRow[]>([]);
        const [hasMore, setHasMore] = sig(false);
        const [pausedAll, setPausedAll] = sig<JobFlag | null>(null);
        const [dropped, setDropped] = sig<DroppedEvents[]>([]);
        const [nowMs, setNowMs] = sig(0);
        const [error, setError] = sig<string | null>(null);
        const [filters, setFilters] = sig<RunsFilters>({ droneId: "", source: "all", result: "all" });
        const [selectedId, setSelectedId] = sig<string | null>(null);
        const [selectedRow, setSelectedRow] = sig<RunRow | null>(null);
        const [steps, setSteps] = sig<DroneRun | null>(null);
        const [busyKey, setBusyKey] = sig("");
        this.nextRuns = nextRuns;
        this.runs = runs;
        this.hasMore = hasMore;
        this.pausedAll = pausedAll;
        this.dropped = dropped;
        this.nowMs = nowMs;
        this.error = error;
        this.filters = filters;
        this.selectedId = selectedId;
        this.selectedRow = selectedRow;
        this.steps = steps;
        this.busyKey = busyKey;
        this.setNextRuns = setNextRuns;
        this.setRuns = setRuns;
        this.setHasMore = setHasMore;
        this.setPausedAll = setPausedAll;
        this.setDropped = setDropped;
        this.setNowMs = setNowMs;
        this.setError = setError;
        this.setFilters = setFilters;
        this.setSelectedId = setSelectedId;
        this.setSelectedRow = setSelectedRow;
        this.setSteps = setSteps;
        this.setBusyKey = setBusyKey;
        this.onFailing = onFailing;
    }

    /** Follow the runs while the section is shown; stop when it isn't. */
    setVisible(visible: boolean): void {
        if (visible && this.unsubs.length === 0) {
            this.unsubs = [
                onMuxEvent(WpsEvent.JobsChanged, () => this.scheduleRefresh()),
                onMuxEvent(WpsEvent.CronChanged, () => this.scheduleRefresh()),
            ];
            this.poll = setInterval(() => void this.refresh(), POLL_MS);
            void this.refresh();
        } else if (!visible && this.unsubs.length > 0) {
            this.stop();
        }
    }

    stop(): void {
        for (const off of this.unsubs) off();
        this.unsubs = [];
        if (this.poll) clearInterval(this.poll);
        this.poll = null;
        if (this.debounce) clearTimeout(this.debounce);
        this.debounce = null;
    }

    private scheduleRefresh(): void {
        if (this.debounce) clearTimeout(this.debounce);
        this.debounce = setTimeout(() => {
            this.debounce = null;
            void this.refresh();
        }, DEBOUNCE_MS);
    }

    private requestFor(before?: number): Parameters<typeof RpcApi.RunsListCommand>[1] {
        const f = this.filters();
        return {
            ...(f.droneId ? { drone_id: f.droneId } : {}),
            ...(f.source !== "all" ? { source: f.source } : {}),
            ...(f.result !== "all" ? { result: f.result } : {}),
            limit: PAGE,
            ...(before != null ? { before } : {}),
        };
    }

    /** Runs list jobs one at a time, in the order they were asked for: a refresh never overtakes a page load. */
    private enqueue(job: () => Promise<void>): Promise<void> {
        const run = this.tail.then(job, job);
        this.tail = run.catch(() => {});
        return run;
    }

    /** One `runs.list` refresh at a time; one asked for meanwhile runs once after it. Older pages stay loaded. */
    async refresh(): Promise<void> {
        if (this.refreshRunning) {
            this.refreshWanted = true;
            return this.tail;
        }
        this.refreshRunning = true;
        return this.enqueue(async () => {
            try {
                do {
                    this.refreshWanted = false;
                    const gen = this.filterGen;
                    try {
                        const res = await RpcApi.RunsListCommand(TabRpcClient, this.requestFor());
                        // A filter change meanwhile supersedes this page: its rows are the old filter's.
                        if (gen === this.filterGen) {
                            await this.applyRefreshed(res, gen);
                            if (gen === this.filterGen) this.setError(null);
                        }
                    } catch {
                        if (gen === this.filterGen) this.setError(t("drone.runs.loadFailed"));
                    }
                } while (this.refreshWanted);
            } finally {
                this.refreshRunning = false;
            }
        });
    }

    /**
     * A fresh first page over the rows already shown: pages loaded with Older runs stay under it.
     * If more than a page arrived since the last refresh, the fresh page may stop newer than every
     * retained row: page with `before` until the boundary is reached, or reset to the fresh page if
     * continuity cannot be established, so the loaded history never has a gap.
     */
    private async applyRefreshed(res: Awaited<ReturnType<typeof RpcApi.RunsListCommand>>, gen: number = this.filterGen): Promise<void> {
        if (gen !== this.filterGen) return;
        const previous = this.runs();
        const freshIds = new Set(res.runs.map((r) => r.id));
        const previousIds = new Set(previous.map((r) => r.id));
        const retained = previous.filter((r) => !freshIds.has(r.id));
        const oldestFresh = res.runs.at(-1)?.started_at_ms;
        const newestRetained = retained.reduce((max, r) => Math.max(max, r.started_at_ms), -Infinity);
        let rows = [...res.runs];
        let hasMore = res.has_more;
        let keepRetained = true;
        // Overlap with a loaded row means the fresh page still reaches the loaded history. With no
        // overlap and older rows retained, runs between the fresh page and the retained rows may be
        // missing (more than a page arrived since the last refresh).
        const reachesLoaded = res.runs.some((r) => previousIds.has(r.id));
        if (rows.length > 0 && retained.length > 0 && res.has_more && !reachesLoaded && oldestFresh != null) {
            const seen = new Set(freshIds);
            let pageRes = res;
            let reached = false;
            for (let page = 0; page < BRIDGE_PAGES; page++) {
                const last = rows.at(-1);
                if (!last || !pageRes.has_more) break;
                pageRes = await RpcApi.RunsListCommand(TabRpcClient, this.requestFor(last.started_at_ms));
                if (gen !== this.filterGen) return;
                for (const r of pageRes.runs) {
                    if (!seen.has(r.id)) {
                        seen.add(r.id);
                        rows.push(r);
                    }
                }
                if (pageRes.runs.length === 0) break;
                const boundary = rows.at(-1)?.started_at_ms;
                if (boundary != null && boundary <= newestRetained) {
                    reached = true;
                    break;
                }
            }
            if (reached) {
                hasMore = pageRes.has_more;
            } else {
                rows = [...res.runs];
                hasMore = res.has_more;
                keepRetained = false;
            }
        }
        const oldest = rows.at(-1)?.started_at_ms;
        const seenRows = new Set(rows.map((r) => r.id));
        // Older pages stay under the fresh one only while the fresh set is partial: a complete page
        // (no more) holds every row matching the filters, so a cached row missing from it has stopped
        // matching (an older running row that finished). While partial, keep rows that still match
        // the result filter by their last seen state.
        const resultFilter = this.filters().result;
        const kept =
            keepRetained && oldest != null && hasMore
                ? retained.filter(
                      (r) => !seenRows.has(r.id) && r.started_at_ms <= oldest && DroneRunsModel.matchesResult(resultFilter, r),
                  )
                : [];
        const merged = [...rows, ...kept];
        this.setNextRuns(res.next_runs);
        this.setPausedAll(res.paused_all);
        this.setDropped(res.dropped);
        this.setNowMs(res.now_ms);
        this.setHasMore(hasMore);
        this.setRuns(merged);
        this.onFailing?.(merged.filter((r) => r.failing).length);
        const id = this.selectedId();
        if (id) {
            const row = merged.find((r) => r.id === id);
            if (row) {
                // Back in the loaded history: the out-of-page flag no longer applies to it.
                this.selectionOutOfPage = false;
                const prev = this.selectedRow();
                this.setSelectedRow(row);
                // A run that finished (or gained its drone run) while open gets its trace re-read.
                if (prev && (prev.drone_run_id !== row.drone_run_id || (prev.ended_at_ms == null) !== (row.ended_at_ms == null))) {
                    if (row.drone_run_id) void this.loadSteps(row, row.drone_run_id);
                }
            } else if (!this.selectionOutOfPage) {
                // The selected run left the history (it stopped matching the filters, or a filter
                // change cleared the history under it): close its detail. An out-of-page deep-link
                // selection (never in the loaded history) stays open — its absence here says
                // nothing about whether it still matches.
                this.setSelectedId(null);
                this.setSelectedRow(null);
                this.setSteps(null);
            }
        }
    }

    /** Whether a cached row still matches the result filter, with the server's own buckets (runs.rs). */
    private static matchesResult(filter: string, row: RunRow): boolean {
        if (filter === "all") return true;
        if (filter === "failing") return row.failing;
        if (filter === "running") return row.result === "running" || row.result === "pending" || row.result === "waiting";
        return row.result === filter;
    }

    /** The next page of history, appended after the runs already shown (behind any refresh in flight). */
    async loadOlder(): Promise<void> {
        return this.enqueue(async () => {
            const gen = this.filterGen;
            const shown = this.runs();
            const last = shown.at(-1);
            if (!last) return;
            try {
                const res = await RpcApi.RunsListCommand(TabRpcClient, this.requestFor(last.started_at_ms));
                if (gen !== this.filterGen) return;
                const seen = new Set(this.runs().map((r) => r.id));
                this.setRuns([...this.runs(), ...res.runs.filter((r) => !seen.has(r.id))]);
                this.setHasMore(res.has_more);
                this.setError(null);
            } catch {
                if (gen === this.filterGen) this.setError(t("drone.runs.loadFailed"));
            }
        });
    }

    setFilter(patch: Partial<RunsFilters>): void {
        this.filterGen++;
        // A new filter is a new history: an out-of-page selection no longer gets a pass, so the
        // next refresh closes it if it is absent from the new filter's rows.
        this.selectionOutOfPage = false;
        this.setFilters({ ...this.filters(), ...patch });
        // A new filter is a new history: the rows kept under a refresh are only this filter's own.
        this.setRuns([]);
        this.setHasMore(false);
        void this.refresh();
    }

    /** Select a run for its detail; its step trace loads when the run has steps. */
    select(row: RunRow | null): void {
        // A row outside the loaded history is a deep-link hit (resolveRequest selects after
        // loading the newest page): refreshes must not close it for being absent. A row in the
        // history gets no such pass.
        this.selectionOutOfPage = row != null && !this.runs().some((r) => r.id === row.id);
        this.setSelectedId(row?.id ?? null);
        this.setSelectedRow(row);
        this.setSteps(null);
        if (row?.drone_run_id) void this.loadSteps(row, row.drone_run_id);
    }

    private async loadSteps(row: RunRow, runId: string): Promise<void> {
        try {
            // One trace row by id: the list command only returns the newest 200 runs of a drone.
            const trace = await RpcApi.GetDroneRunCommand(TabRpcClient, { run_id: runId });
            if (this.selectedId() === row.id) {
                this.setSteps(trace ?? null);
            }
        } catch {
            // No steps shown; the detail's other fields still read.
        }
    }

    /**
     * Resolve a deep link's value — a run id, or an older trigger/job id — to a run in the history:
     * the loaded page first, then one wide unfiltered page. A trigger id with no run yet filters
     * the history to its drone so the landing is still beside its runs.
     */
    async resolveRequest(value: string): Promise<boolean> {
        const loaded = this.runs().find((r) => r.id === value || r.job_id === value);
        if (loaded) {
            this.select(loaded);
            return true;
        }
        let found = false;
        await this.enqueue(async () => {
            try {
                const first = await RpcApi.RunsListCommand(TabRpcClient, { limit: 200 });
                const nextRuns = first.next_runs;
                let hit = first.runs.find((r) => r.id === value || r.job_id === value);
                // An older run sits deeper: page back until it is found or the history ends.
                let res = first;
                for (let page = 0; !hit && res.has_more && page < 9; page++) {
                    const last = res.runs.at(-1);
                    if (!last) break;
                    res = await RpcApi.RunsListCommand(TabRpcClient, { limit: 200, before: last.started_at_ms });
                    hit = res.runs.find((r) => r.id === value || r.job_id === value);
                }
                const trigger = nextRuns.find((n) => n.trigger_id === value);
                const droneId = hit?.drone_id || trigger?.drone_id || "";
                this.setFilters({ droneId, source: "all", result: "all" });
                if (droneId) {
                    // The shown history is this drone's own, matching the filter the control now claims;
                    // keeping the wide page would strand other drones' runs under the filter at the next refresh.
                    const filtered = await RpcApi.RunsListCommand(TabRpcClient, { drone_id: droneId, limit: PAGE });
                    this.setRuns([]);
                    await this.applyRefreshed(filtered);
                } else {
                    // The deeper pages only found the hit: the loaded history stays the newest page, so a
                    // refresh merges over the newest rows and not over a much older page (with a gap).
                    this.setNextRuns(first.next_runs);
                    this.setPausedAll(first.paused_all);
                    this.setDropped(first.dropped);
                    this.setNowMs(first.now_ms);
                    this.setHasMore(first.has_more);
                    this.setRuns(first.runs);
                    this.onFailing?.(first.runs.filter((r) => r.failing).length);
                }
                if (hit) this.select(hit);
                found = hit != null;
            } catch {
                found = false;
            }
        });
        return found;
    }

    async togglePauseAll(): Promise<void> {
        const paused = this.pausedAll() != null;
        this.setBusyKey("pause-all");
        // A refusal resolves with ok:false rather than throwing, and the refresh after the action
        // clears the error on success — so the failure is set only once the refresh has settled.
        let failure: string | null = null;
        try {
            const res = await RpcApi.JobsActCommand(TabRpcClient, { action: paused ? "resume_all" : "pause_all" });
            if (!res.ok) failure = res.error || t("drone.when.actFailed");
        } catch (e) {
            failure = refusalText(e);
        }
        this.setBusyKey("");
        await this.refresh();
        if (failure) this.setError(failure);
    }

    /** Answer a run that asks what to do with the step AgentMux stopped in. Resolves to why it was refused, or "". */
    async answer(runId: string, action: RunAnswer, output?: unknown): Promise<string> {
        this.setBusyKey(`answer:${runId}`);
        let refused = "";
        try {
            await RpcApi.ResolveDroneRunCommand(TabRpcClient, { run_id: runId, action, ...(action === "skip" ? { output } : {}) });
        } catch (e) {
            refused = refusalText(e).replace(/^resolvedronerun: /, "");
        }
        this.setBusyKey("");
        await this.refresh();
        return refused;
    }

    async runNow(triggerId: string): Promise<void> {
        this.setBusyKey(`run:${triggerId}`);
        let failure: string | null = null;
        try {
            const res = await RpcApi.JobsActCommand(TabRpcClient, { action: "run_now", job_id: triggerId });
            if (!res.ok) failure = res.error || t("drone.when.actFailed");
        } catch (e) {
            failure = refusalText(e);
        }
        this.setBusyKey("");
        await this.refresh();
        if (failure) this.setError(failure);
    }
}
