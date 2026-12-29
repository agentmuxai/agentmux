// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useHistoryPagination — owns the persisted-session history slice that
 * sits above the live stream in the agent document.
 *
 * Step 5 of docs/specs/SPEC_AGENT_VIEW_MODULARIZATION_2026_04_13.md.
 *
 * On mount the hook fires an async initial load: read `session:line_count`
 * for the block, fetch the trailing 200 lines, dispatch a HistoryLoaded
 * command to the agent-document-store, and store the resulting offset
 * for later page-up calls. The hook NEVER blocks the UI — failures are
 * non-fatal and just log a warning. Live-stream events keep flowing
 * through useAgentStream regardless of whether history is loaded.
 *
 * Subsequent page-up calls (the user scrolling near the top of the
 * document view) call `loadOlder()` which fetches the previous 200-line
 * page and dispatches another HistoryLoaded. The reducer in
 * agent-document-store owns dedup against in-flight stream nodes; the
 * old `documentVersion` mechanism that bridged this hook and
 * useAgentStream is no longer needed.
 *
 * Returns:
 *   - `historyOffset` — line index where the loaded slice begins
 *   - `historyTotal`  — actual available line count (clamped to the
 *                       backend's event ring buffer window, NOT the
 *                       all-time `session:line_count`)
 *   - `loadingOlder`  — true while a page-up fetch is in flight
 *   - `loadOlder`     — async handler the document view calls when the
 *                       user scrolls near the top
 */

import { isConnectionLost } from "@/app/store/connection-lost";
import { batch, createSignal, onCleanup, onMount, type Accessor, type Setter, untrack } from "solid-js";
import { hasScrolledUpMemo, noteOlderHistoryLoaded } from "../virtualization/scroll-memo";
import { msSinceLastInput } from "@/app/store/last-input";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { noteTaskFrame } from "../../../agent-model/task-outcomes";
import { parseHistoryLines, parseHistoryLinesInSlices, type ParsedHistory } from "../parseHistoryLines";
import { historyPin, type TranscriptSettleLatch } from "../transcript-cursor";

import type { DocumentState, FilterState, LogFn } from "../../../agent-model/types";
import { endHistoryLoad } from "@/app/store/agent-document-store";
import { logAgentOpenRest, markAgentOpen } from "../open-trace";
import { hiddenFill } from "./hidden-fill";
import { linesBytes, planFill, runHistoryFill } from "./history-fill";
import { findEarlierCalls, isUnnamedRow, type EarlierLines } from "./call-lookback";
import { HUGE_TRANSCRIPT_BYTES, OPEN_TAIL_BYTES, readOpenTail, startsAtTurn, type OpenTailResult } from "./open-tail";
import type { RemotePage, RemotePaneSource } from "../remote-pane-source";

interface UseHistoryPaginationOptions {
    blockId: string;
    /**
     * Per-pane model handle returned by `registerPane`. Threaded in so
     * the hook's dispatch sites are default-safe against post-unmount
     * races. PR-4 of the cascade follow-up sequence. See
     * `agent-pane-model.ts`. Replaces both the previous
     * `dispatchDocIfRegistered` / `dispatchPaneIfRegistered` imports
     * AND the local `mounted` closure flag — the model's disposed
     * flag now owns the post-unmount drop.
     */
    model: AgentPaneModel;
    /**
     * Accessor for the document's stream-event format, e.g.
     * "claude-stream-json", "codex-json", etc. Passed reactively because
     * the format may not be available at hook-mount time (block meta
     * loads asynchronously).
     */
    outputFormat: Accessor<string>;
    /**
     * This pane's agent name (`block.meta.agentName`), threaded to
     * `parseHistoryLines` → `parser.setAgentId` so replayed jekt markers
     * resolve direction (FROM == this agent → outgoing bubble). Accessor
     * because block meta loads asynchronously, same as `outputFormat`.
     * Optional; missing name falls back to "incoming".
     */
    agentName?: Accessor<string>;
    /**
     * Option E (PR #1007 backend / this PR frontend): agent definition
     * id, used to read the snapshot from the agent-anchored session
     * zone `agent:<definitionId>:current` instead of the per-block
     * `<blockId>/output.state.json`. When unset (legacy callers, picker
     * screen), the snapshot fast-path is skipped and the hook falls
     * straight through to the NDJSON ring-buffer replay.
     */
    definitionId?: string;
    /** Called once when the initial history load is complete (or immediately
     *  for an empty document). Used to gate the new-message enter animation
     *  so history rows don't animate on open/restore. See PR #1212. */
    onHistoryReady?: () => void;
    /**
     * Schema-v2 restore: called when a v2 snapshot is successfully read and
     * its overlay state (DocumentState + pane flags) should be applied. The
     * caller owns the atoms; the hook passes the deserialized overlay so the
     * caller can apply it without coupling this hook to the atom types.
     */
    onSnapshotOverlay?: (overlay: {
        documentState: Partial<DocumentState>;
        detailsOpen?: boolean;
    }) => void;
    /**
     * Told where the initial load ended — the stream, generation and line
     * its history covers up to — so the live stream places its records
     * after it (Phase 5a-4, `transcript-cursor.ts`). Settled once on every
     * outcome: `"empty"` for nothing to show, `null` when the load can't say.
     */
    transcriptSettle?: TranscriptSettleLatch;
    log: LogFn;
    /**
     * Restore only this many trailing turns instead of the whole
     * `RESTORE_WINDOW_LINES` window: the pane's live feed keeps the turn in
     * flight plus its last K finished turns and rolls the rest off right
     * after the restore, so reading, sending and parsing them was wasted —
     * in one real transcript the last 6 turns were 39% of the window
     * (SPEC_AGENT_OPEN_LATENCY_2026_09_27.md §4.5). Called once, when the
     * restore reads. Undefined: the whole window.
     */
    restoreTurns?: () => number | undefined;
    /**
     * Restore at most this many transcript bytes from the window's end
     * (`tail_bytes`; applied after `restoreTurns`). Called once, when the
     * restore reads. Undefined: no byte limit.
     */
    restoreBytes?: () => number | undefined;
    /**
     * The background history fill waits while this is true: the pane's window
     * can't be seen, a hidden tab's pane is not allowed to fill now
     * (hidden-fill.ts), or the reader has scrolled off the bottom. At the
     * bottom a prepend above the rows changes nothing on screen; scrolled up it
     * would move them, and the view's anchoring covers only a prepend it starts
     * itself (a scroll-up's `loadOlder`).
     */
    fillPaused?: () => boolean;
    /** The pane's tab is hidden now: its fill pages run one at a time with the other hidden panes' (hidden-fill.ts). */
    fillHidden?: () => boolean;
    /** A remote pane's transcript (remote-pane-source.ts): its history is read from there, not from this block. */
    remote?: RemotePaneSource;
}

interface UseHistoryPagination {
    historyOffset: Accessor<number>;
    historyTotal: Accessor<number>;
    loadingOlder: Accessor<boolean>;
    loadOlder: () => Promise<void>;
    /** The first read has not ended yet: nothing is known of what is earlier. */
    opening: Accessor<boolean>;
    /** The first read ended without the history. */
    openFailed: Accessor<boolean>;
    /**
     * True when this pane mounted against a v2 snapshot whose `sourceBlockId`
     * names a DIFFERENT block, AND no `definitionId` was available to resolve
     * the cross-block fast path (legacy/picker callers only — see
     * useHistoryPagination.ts's `v2SameBlock`). Such a pane
     * fell through to NDJSON replay on its own empty block and has no real
     * continuity: it must NOT overwrite the agent-anchored snapshot, or it
     * would repoint it at its own (near-empty) block and make the original
     * block's conversation unrestorable. The caller gates `writeSnapshotNow`
     * on this.
     *
     * NOT set for a definitionId-bearing cross-block continuation that
     * successfully restores via the fast path (#1397) — that pane's live
     * state correctly reflects the full history via the global output zone,
     * exactly like a same-block reopen, so its writes are safe and expected.
     */
    snapshotIsForeignBlock: Accessor<boolean>;
}

const PAGE_SIZE = 200;

/**
 * Lines a scroll-up page loads. Most transcript lines are streaming deltas
 * (~83%), so a 200-line page showed almost nothing; 2,000 lines parse in
 * ~7 ms (SPEC_AGENT_OPEN_LATENCY_2026_09_27.md §4.5).
 */
export const OLDER_PAGE_LINES = 2_000;

/** The one output format whose turns the first screen's seam is placed by. */
const CLAUDE_FORMAT = "claude-stream-json";

/** The background fill waits until the user has done nothing in the window for this long. */
const FILL_QUIET_MS = 1_000;

/** Waits before each new try of the usual open, when srv asks for a retry. */
export const HISTORY_RETRY_MS = [1_000, 3_000, 8_000] as const;

/**
 * Whether a failed history read is worth trying again: srv says "retry" while it
 * can't serve the read yet (an index being rebuilt, a transcript repaired after
 * store damage), a timed-out request may simply have been slow, and one whose
 * connection closed is read again on the next.
 */
export function isRetriableHistoryError(reason: string): boolean {
    return isConnectionLost(reason) || /\bretry\b|unavailable right now|timed? ?out/i.test(reason);
}

const whenIdle = (): Promise<void> =>
    new Promise((resolve) => {
        if (typeof requestIdleCallback === "function") requestIdleCallback(() => resolve(), { timeout: 500 });
        else setTimeout(resolve, 0);
    });

/**
 * Schema versions. v2 = overlay only + NDJSON replay. v1 embedded the rows, which say nothing of who
 * wrote them: it is not read, and the transcript is replayed instead.
 */
const SNAPSHOT_SCHEMA_VERSION_V2 = 2;
/** Version written by writeSnapshotNow. */
export const SNAPSHOT_SCHEMA_VERSION = SNAPSHOT_SCHEMA_VERSION_V2;
/**
 * Render viewport: lines loaded on restore. Not a storage cap — see §2 of spec.
 * At most srv's per-read cap (`blockfile:read_range` returns ≤ 10,000 lines
 * from `offset`, so a larger window would drop the NEWEST lines). 10,000
 * lines parse in ~33 ms and the read time doesn't grow with the line count
 * (open-latency spec §4.5). Older turns page in by scrolling up.
 */
export const RESTORE_WINDOW_LINES = 10_000;

const DEFAULT_FILTER_STATE: FilterState = {
    showThinking: false,
    showSuccessfulTools: true,
    showFailedTools: true,
    showIncoming: true,
    showOutgoing: true,
};

/**
 * Seed the pane's context meter from a restored window: the main agent's last
 * API call there (never a `result`'s turn total — REPORT_AGENT_PANE_CONTEXT_
 * METER_2026_10_05.md §2), with the context windows the window's `result`
 * frames reported. The reducer keeps a live reading that beat it and refuses an
 * implausible one. Exported for tests.
 */
export function seedContextFromHistory(
    model: Pick<AgentPaneModel, "dispatchPane">,
    parsed: Pick<ParsedHistory, "lastContext" | "reportedContextWindows">,
): void {
    const ctx = parsed.lastContext;
    const hasWindows = Object.keys(parsed.reportedContextWindows).length > 0;
    if (!ctx && !hasWindows) return;
    // One command either way: its windows merge UNDER any reported live,
    // which `ContextWindowsReported` (the live path's) would overwrite.
    model.dispatchPane({
        type: "ReconcileContextFromHistory",
        tokens: ctx?.tokens ?? null,
        model: ctx?.model ?? null,
        at: ctx?.at ?? null,
        reportedWindows: hasWindows ? parsed.reportedContextWindows : null,
    });
}

export function useHistoryPagination(opts: UseHistoryPaginationOptions): UseHistoryPagination {
    const s = createHistoryState();

    // Initial load — async, non-blocking, fires immediately on mount.
    // Reads the latest PAGE_SIZE lines and prepends them. Dedupes by id
    // against any live events that may have arrived in the meantime
    // during a reconnect (where in-flight turns can briefly appear in
    // both the persisted ring buffer and the live stream).
    onMount(() => startInitialLoad(opts, s));

    return {
        historyOffset: s.historyOffset,
        historyTotal: s.historyTotal,
        loadingOlder: s.loadingOlder,
        loadOlder: () => loadOlder(opts, s),
        opening: s.opening,
        openFailed: s.openFailed,
        snapshotIsForeignBlock: s.snapshotIsForeignBlock,
    };
}

interface HistoryState {
    historyOffset: Accessor<number>;
    setHistoryOffset: Setter<number>;
    historyTotal: Accessor<number>;
    setHistoryTotal: Setter<number>;
    loadingOlder: Accessor<boolean>;
    setLoadingOlder: Setter<boolean>;
    opening: Accessor<boolean>;
    setOpening: Setter<boolean>;
    openFailed: Accessor<boolean>;
    setOpenFailed: Setter<boolean>;
    snapshotIsForeignBlock: Accessor<boolean>;
    setSnapshotIsForeignBlock: Setter<boolean>;
    /** Older pages (a scroll-up's, and the background fill's) read and prepend one at a time, so each starts where the last one ended. */
    pageChain: Promise<unknown>;
    /** The transcript generation `historyOffset` counts lines of; a clean-up that rewrites it starts another. */
    gen?: string;
    /** Whether the context meter needs no more seeding. A first screen that held no call turns it on, so an older page that has one seeds it instead. */
    contextSeeded: boolean;
    /** How often a remote pane has started over on another transcript: a page read before the last time is not of it. */
    startOvers: number;
    /** False once the pane has closed: nothing is dispatched after that. */
    mounted: boolean;
    /** The background fill is running: it reads the lines a look back would. */
    filling: boolean;
    /** Calls looked for below a read and not found (or being looked for), in the transcript generation `gen`. */
    sought: { gen?: string; ids: Set<string> };
}

function createHistoryState(): HistoryState {
    const [historyOffset, setHistoryOffset] = createSignal(0);
    const [historyTotal, setHistoryTotal] = createSignal(0);
    const [loadingOlder, setLoadingOlder] = createSignal(false);
    const [opening, setOpening] = createSignal(true);
    const [openFailed, setOpenFailed] = createSignal(false);
    const [snapshotIsForeignBlock, setSnapshotIsForeignBlock] = createSignal(false);
    return {
        historyOffset,
        setHistoryOffset,
        historyTotal,
        setHistoryTotal,
        loadingOlder,
        setLoadingOlder,
        opening,
        setOpening,
        openFailed,
        setOpenFailed,
        snapshotIsForeignBlock,
        setSnapshotIsForeignBlock,
        pageChain: Promise.resolve(),
        contextSeeded: true,
        startOvers: 0,
        mounted: true,
        filling: false,
        sought: { ids: new Set() },
    };
}

// Every page parsed here — the newest window first, older pages later — also
// tells the Activity Dock which background tasks ended (agent-model/task-outcomes.ts).
function parseOptsAt(opts: UseHistoryPaginationOptions, resp: { stream?: string; gen?: string }, firstLine: number) {
    const parseOpts = {
        onTaskFrame: (frame: Record<string, unknown>, at: number | undefined) => noteTaskFrame(opts.blockId, frame, at),
    };
    // With where the read's first line sits in the transcript, so each tool
    // node records its result's line and the pane can unload it
    // (SPEC_AGENT_PANE_TOOL_RESULT_UNLOADING_2026_10_01.md §3.2). Without a
    // stream and generation the line can't be read back reliably: no source.
    return {
        ...parseOpts,
        idFirstLine: firstLine,
        idGen: resp.gen,
        ...(resp.stream && resp.gen ? { source: { stream: resp.stream, gen: resp.gen, firstLine } } : {}),
    };
}

/** The lines just below line `before` of what this pane reads from, for a tool's call that a read started under. */
async function linesBelow(opts: UseHistoryPaginationOptions, gen: string | undefined, before: number, max: number): Promise<EarlierLines | null> {
    if (opts.remote) {
        const page = await opts.remote.older(before, max);
        return page && { lines: page.lines, from: page.from_line };
    }
    const offset = Math.max(0, before - max);
    const resp = await RpcApi.BlockfileReadRangeCommand(TabRpcClient, {
        block_id: opts.blockId,
        filename: "output",
        offset,
        limit: before - offset,
        ...(gen ? { expect_gen: gen } : {}),
    }, { timeout: 15000 });
    return resp.gen_mismatch ? null : { lines: resp.lines ?? [], from: offset };
}

/** Names the rows of a read that started under their calls (call-lookback.ts). Adds no rows and moves no offset. */
function nameRowsFromBelow(opts: UseHistoryPaginationOptions, s: HistoryState, nodes: ParsedHistory["nodes"], readStart: number, gen?: string): void {
    // While the fill runs, what it leaves unnamed is looked for when it stops.
    if (s.filling || readStart <= 0) return;
    if (s.sought.gen !== gen) s.sought = { gen, ids: new Set() };
    const sought = s.sought.ids;
    const ids = nodes.filter((n) => isUnnamedRow(n) && !sought.has(n.id)).map((n) => n.id);
    if (ids.length === 0) return;
    for (const id of ids) sought.add(id);
    void findEarlierCalls(
        ids,
        readStart,
        (before, max) => (s.mounted ? linesBelow(opts, gen, before, max) : Promise.resolve(null)),
        (lines) => parseHistoryLines(lines, opts.outputFormat(), opts.agentName?.()).nodes,
    )
        .then((calls) => {
            for (const call of calls) sought.delete(call.id);
            if (s.mounted && calls.length > 0) batch(() => opts.model.dispatchDoc({ type: "ToolCallsFound", calls }));
        })
        .catch((err) => {
            for (const id of ids) sought.delete(id);
            opts.log("history", `reading back for a tool's name failed: ${err?.message ?? String(err)}`, "warn");
        });
}

/** With no fill, or after it: the rows still unnamed, looked for below the lowest line loaded. */
function nameRowsStillUnnamed(opts: UseHistoryPaginationOptions, s: HistoryState): void {
    if (s.mounted) nameRowsFromBelow(opts, s, untrack(opts.model.document), s.historyOffset(), s.gen);
}

function exclusive<T>(s: HistoryState, fn: () => Promise<T>): Promise<T> {
    const p = s.pageChain.then(fn, fn);
    s.pageChain = p.catch(() => undefined);
    return p;
}

/**
 * Read the page of up to `maxLines` lines just below what is loaded and
 * prepend it. `expectGen`: read only that generation of the file.
 * `tailBytes`: keep only the newest lines that fit (the restore's budget);
 * `trimmed` then says the page starts above where it was asked to.
 * Null: nothing loaded (at the start, or the file is another generation).
 */
async function fetchOlderPage(
    opts: UseHistoryPaginationOptions,
    s: HistoryState,
    maxLines: number,
    extra?: { expectGen?: string; tailBytes?: number; alignFloor?: number; unloadResults?: boolean },
): Promise<{ lines: number; bytes: number; nodes: number; trimmed: boolean } | null> {
    const currentOffset = s.historyOffset();
    if (currentOffset === 0) return null; // already at the beginning
    if (opts.remote) return fetchOlderRemotePage(opts, s, opts.remote, maxLines);
    const newOffset = Math.max(0, currentOffset - maxLines);
    const expectGen = extra?.expectGen ?? s.gen;
    const readLines = (offset: number, limit: number, tailBytes?: number) =>
        RpcApi.BlockfileReadRangeCommand(TabRpcClient, {
            block_id: opts.blockId,
            filename: "output",
            offset,
            limit,
            ...(expectGen ? { expect_gen: expectGen } : {}),
            ...(tailBytes ? { tail_bytes: tailBytes } : {}),
        }, { timeout: 15000 });

    const resp = await readLines(newOffset, currentOffset - newOffset, extra?.tailBytes);
    if (resp.gen_mismatch) {
        // The fill stops: these lines aren't this document's.
        if (extra?.expectGen) return null;
        // Rewritten under the pane (a clean-up joins lines): read below where its first line is now.
        if (!resp.gen || typeof resp.offset !== "number") {
            opts.log("history", "the history was rewritten; reopen the pane to read earlier messages", "warn");
            return null;
        }
        s.gen = resp.gen;
        s.setHistoryOffset(resp.offset);
        return fetchOlderPage(opts, s, maxLines, extra);
    }
    let readStart = typeof resp.offset === "number" ? resp.offset : newOffset;
    const trimmed = readStart > newOffset;
    let lines = resp.lines ?? [];
    let stamps = resp.stamps;

    // An older page parses apart from the rows below it, and a streamed run that
    // straddled the seam would get two ids and show as two rows, or a tool row
    // would lose its command. So a page starts at a turn start (`alignFloor` is
    // the lowest line it may read): the lines before the first one wait for the
    // next page, and a page with none reads further back until it has one. A page
    // the byte budget cut was already placed at a turn start by srv. The window's
    // own top is as the usual open leaves it, and the file's first line needs no cut.
    if (extra?.alignFloor !== undefined && !trimmed) {
        let first = lines.findIndex(startsAtTurn);
        while (first < 0 && readStart > extra.alignFloor) {
            const more = Math.min(maxLines, readStart - extra.alignFloor);
            const prev = await readLines(readStart - more, more);
            if (prev.gen_mismatch) return null;
            lines = [...(prev.lines ?? []), ...lines];
            stamps = stamps && prev.stamps ? [...prev.stamps, ...stamps] : undefined;
            readStart -= more;
            first = lines.findIndex(startsAtTurn);
        }
        if (first > 0 && readStart > 0) {
            lines = lines.slice(first);
            stamps = stamps?.slice(first);
            readStart += first;
        }
    }

    const parsed = await parseHistoryLinesInSlices(lines, opts.outputFormat(), opts.agentName?.(), stamps, parseOptsAt(opts, resp, readStart));
    if (!s.mounted) return null;
    const newNodes = parsed.nodes;
    if (newNodes.length > 0) {
        // batch() ensures HistoryLoaded's documentAtom write is not a
        // standalone runUpdates frame that could interleave with a
        // concurrent RAF StreamFlush if both land in the same browser
        // task. Without batch(), two independent documentAtom writes
        // can race to trigger <Index> reconcileArrays from separate
        // frames → replaceChild NotFoundError.
        // (SPEC_REPLACECHILD_CRASH_FULL_ANALYSIS_AND_FIX_2026-06-06.md §3.2)
        // The fill's rows are above the screen and collapsed: their results
        // would unload in the next pass, so they arrive unloaded.
        batch(() => opts.model.dispatchDoc({ type: "HistoryLoaded", nodes: newNodes, unloadResults: extra?.unloadResults === true }));
    }
    if (!s.contextSeeded && (parsed.lastContext || Object.keys(parsed.reportedContextWindows).length > 0)) {
        s.contextSeeded = true;
        seedContextFromHistory(opts.model, parsed);
    }

    s.setHistoryOffset(readStart);
    s.gen = resp.gen;
    nameRowsFromBelow(opts, s, newNodes, readStart, resp.gen);
    return { lines: lines.length, bytes: linesBytes(lines), nodes: newNodes.length, trimmed };
}

/**
 * Load the previous page of history and prepend to the document.
 * Called by AgentDocumentView when the user scrolls near the top.
 * Idempotent at the start-of-history boundary (returns immediately
 * if `historyOffset === 0`). Guarded against concurrent re-entry.
 */
async function loadOlder(opts: UseHistoryPaginationOptions, s: HistoryState): Promise<void> {
    if (s.historyOffset() === 0) return; // already at the beginning
    if (s.loadingOlder()) return;

    s.setLoadingOlder(true);
    try {
        // Turn starts can be told only in Claude's format; in another, the page is read as asked. A turn is
        // looked for up to a restore window back, so one with no start in reach can't pull in the whole file.
        const alignFloor = opts.outputFormat() === CLAUDE_FORMAT ? Math.max(0, s.historyOffset() - RESTORE_WINDOW_LINES) : undefined;
        const page = await exclusive(s, () => fetchOlderPage(opts, s, OLDER_PAGE_LINES, { alignFloor }));
        if (page && page.nodes > 0) noteOlderHistoryLoaded(opts.blockId);
        opts.log("history", `loaded ${page?.nodes ?? 0} older messages (offset ${s.historyOffset()})`);
    } catch (err: any) {
        opts.log("history", `failed to load older messages: ${err?.message ?? String(err)}`, "warn");
    } finally {
        s.setLoadingOlder(false);
    }
}

function startInitialLoad(opts: UseHistoryPaginationOptions, s: HistoryState): void {
    // Mounted guard (codex P2 on PR #742). If the pane is closed
    // while either RPC round-trip is in flight, AgentPresentationView
    // unregisters the pane-state slot in its own onCleanup, and any
    // post-await `dispatchPane` would throw because the
    // store rejects dispatches against unregistered panes. Track
    // mounted via a flag on the shared state and bail before each post-await
    // dispatch. Both the success path (InitReady + HistoryLoaded)
    // and the error path (InitFailed) need the guard.
    s.mounted = true;
    onCleanup(() => {
        s.mounted = false;
    });

    // Init lifecycle (issue #728 gap 1): dispatch InitStart before the
    // fetch, InitReady on success, InitFailed on error. The reducer
    // gates TurnStart on initPhase.kind !== "InitPending" so we don't
    // accept sends while history is still loading.
    // Soft variant — cascade-during-dispatch could dispose the pane
    // before this fires; retro 2026-05-23 (agent-pane cascade →
    // replaceChild quick-win).
    opts.model.dispatchPane({ type: "InitStart" });
    markAgentOpen(opts.blockId, "history_start");
    if (opts.remote) onCleanup(followStartOvers(s, opts.remote));
    const opened = opts.remote ? openRemoteHistory(opts, s, opts.remote) : openHistory(opts, s);
    void opened.finally(() => s.setOpening(false));
}

/** The feed moved to another transcript: scrolling up reads from where the pane's copy of that one starts. */
function followStartOvers(s: HistoryState, remote: RemotePaneSource): () => void {
    return remote.onStartOver((from) => {
        s.startOvers++;
        s.setHistoryOffset(from);
    });
}

/**
 * A remote pane's parse options: the line numbers, and no stream, so no source. A tool's result is not unloaded to be
 * read back later: this block has no file to read it from.
 */
const remoteParseOpts = (opts: UseHistoryPaginationOptions, page: RemotePage) => parseOptsAt(opts, { gen: page.gen }, page.from_line);

/** A remote pane opens on the newest lines this computer holds of the other computer's agent. */
async function openRemoteHistory(opts: UseHistoryPaginationOptions, s: HistoryState, remote: RemotePaneSource): Promise<void> {
    try {
        const page = await remote.open();
        if (!s.mounted) return;
        markAgentOpen(opts.blockId, "history_read", { history_lines: page.lines.length });
        const parsed = parseHistoryLines(page.lines, opts.outputFormat(), opts.agentName?.(), undefined, remoteParseOpts(opts, page));
        if (parsed.nodes.length > 0) batch(() => opts.model.dispatchDoc({ type: "HistoryLoaded", nodes: parsed.nodes }));
        const next = page.from_line + page.lines.length;
        // Before settling: that lets the held events through at once, and one of them may start the pane over.
        s.setHistoryOffset(page.from_line);
        s.setHistoryTotal(next);
        // Live lines follow on from the last one shown. A feed that never connected says nothing: they join at the first.
        opts.transcriptSettle?.settle(page.gen ? { stream: remote.stream, gen: page.gen, next } : null);
        seedContextFromHistory(opts.model, parsed);
        s.contextSeeded = !!parsed.lastContext || Object.keys(parsed.reportedContextWindows).length > 0;
        nameRowsFromBelow(opts, s, parsed.nodes, page.from_line, page.gen);
        opts.log("history", `remote: ${parsed.nodes.length} nodes from lines [${page.from_line}, ${next}) of ${remote.stream}`);
        opts.model.dispatchPane({ type: "InitReady", at: Date.now() });
        opts.onHistoryReady?.();
    } catch (err: any) {
        if (s.mounted) failHistoryLoad(opts, s, err?.message ?? String(err));
    }
}

/** A remote pane's page above what it shows. None: it shows the start, as far as it can be read. */
async function fetchOlderRemotePage(opts: UseHistoryPaginationOptions, s: HistoryState, remote: RemotePaneSource, maxLines: number) {
    const startOvers = s.startOvers;
    const page = await remote.older(s.historyOffset(), maxLines);
    // Read for a transcript the pane has left since: neither its lines nor its end are this one's.
    if (s.startOvers !== startOvers) return null;
    if (!page || page.lines.length === 0) {
        s.setHistoryOffset(0);
        return null;
    }
    const parsed = parseHistoryLines(page.lines, opts.outputFormat(), opts.agentName?.(), undefined, remoteParseOpts(opts, page));
    if (parsed.nodes.length > 0) batch(() => opts.model.dispatchDoc({ type: "HistoryLoaded", nodes: parsed.nodes }));
    if (!s.contextSeeded && (parsed.lastContext || Object.keys(parsed.reportedContextWindows).length > 0)) {
        s.contextSeeded = true;
        seedContextFromHistory(opts.model, parsed);
    }
    s.setHistoryOffset(page.from_line);
    nameRowsFromBelow(opts, s, parsed.nodes, page.from_line, page.gen);
    return { lines: page.lines.length, bytes: linesBytes(page.lines), nodes: parsed.nodes.length, trimmed: false };
}

async function openHistory(opts: UseHistoryPaginationOptions, s: HistoryState): Promise<void> {
    let firstScreen = false;
    try {
        firstScreen = await openFirstScreen(opts, s);
    } catch (err: any) {
        // Before anything was painted: the usual open still works.
        opts.log("history", `first screen failed (${err?.message ?? String(err)}); opening the usual way`, "warn");
    }
    if (firstScreen) return;
    // Fast path: try the reducer-state snapshot first. If it exists
    // and the schema version matches, restore wholesale and skip
    // the lossy 200-line NDJSON replay. Spec
    // docs/specs/SPEC_AGENT_PANE_STATE_PERSISTENCE_2026_05_15.md §4.4.
    //
    // Option E (PR #1007 backend, this PR frontend): when a
    // `definitionId` is available, read from the agent-anchored
    // session zone (`agent:<defId>:current`) so continuation is
    // structural — any new pane for the same agent definition
    // picks up where the last one left off. When the caller
    // didn't pass `definitionId` (legacy / picker), skip the
    // fast path and fall straight through to the NDJSON replay.
    // P2 fix on #1008 reagent: prior version threw an exception
    // purely for control flow into the catch arm — clean code
    // path but emitted a stack on every legacy mount. Use an
    // explicit early-skip instead.
    if (opts.definitionId && (await restoreFromSnapshot(opts, s))) return;
    await loadUsualHistory(opts, s);
}

// Schema v2: apply DocumentState + pane overlay via the caller's callback.
function applySnapshotOverlay(opts: UseHistoryPaginationOptions, snapshot: any): void {
    const ds = snapshot.documentState;
    if (!ds || !opts.onSnapshotOverlay) return;
    opts.onSnapshotOverlay({
        documentState: {
            collapsedNodes: new Set<string>(ds.collapsedNodeIds ?? []),
            pinnedNodes: new Set<string>(ds.pinnedNodeIds ?? []),
            // Restored history renders collapsed: a row held open keeps its whole preview in the page, and
            // opening a pane with 40 of them cost ~20 000 elements and ~0.5 GB for the few seconds they stayed.
            heldOpenNodes: new Set<string>(),
            scrollPosition: typeof ds.scrollPosition === "number" ? ds.scrollPosition : 0,
            filter: ds.filter ?? DEFAULT_FILTER_STATE,
        },
        detailsOpen: snapshot.paneState?.detailsOpen,
    });
}

// First screen (SPEC_AGENT_OPEN_FIRST_SCREEN_THEN_REST_2026_10_19.md): one
// small read paints the newest ~64 KB and lets the user send at once; the
// rest of the restore window fills in afterwards, a page at a time, on
// idle. True when the pane opened this way; false: open the usual way
// (srv has no open tail for this file, or a snapshot only that path
// restores from).
async function openFirstScreen(opts: UseHistoryPaginationOptions, s: HistoryState): Promise<boolean> {
    // A pane that was scrolled up goes back to its row once its history has
    // loaded, and that row may be older than a first screen.
    if (hasScrolledUpMemo(opts.blockId)) return firstScreenFallback(opts, "scrolled_up");
    // Claude transcripts only: its turn starts are what a seam can safely sit at.
    // The format may not be known yet; it is checked again after the read.
    const format = opts.outputFormat();
    if (format && format !== CLAUDE_FORMAT) return firstScreenFallback(opts, "format");
    const tailTurns = opts.restoreTurns?.();
    const tail = await readOpenTail(
        {
            block_id: opts.blockId,
            filename: "output",
            tail_bytes: OPEN_TAIL_BYTES,
            ...(opts.definitionId ? { definition_id: opts.definitionId } : {}),
            ...(tailTurns ? { tail_turns: tailTurns } : {}),
        },
        { stopped: () => !s.mounted },
    );
    if (!s.mounted) return true;
    markAgentOpen(opts.blockId, "first_screen_attempt", { tail_lines: tail?.lines.length ?? 0 });
    if (!tail) return firstScreenFallback(opts, "no_tail");
    if (opts.outputFormat() !== CLAUDE_FORMAT) return firstScreenFallback(opts, "format");
    // The older part parses on its own later. A first screen that starts inside a
    // long response would show it as two rows once that part arrives, so such a
    // slice isn't used: the usual open parses it whole.
    // A transcript this large is not opened the usual way (srv refuses to read it whole, and its
    // index can be minutes behind): its first screen is used as it is, seam and all.
    if (tail.start_line > 0 && !startsAtTurn(tail.lines[0]) && (tail.size ?? 0) < HUGE_TRANSCRIPT_BYTES) {
        opts.log("history", "first screen starts mid-turn; opening the usual way");
        return firstScreenFallback(opts, "mid_turn");
    }

    let snapshot: any;
    if (tail.snapshot) {
        try {
            snapshot = JSON.parse(tail.snapshot);
        } catch {
            snapshot = undefined;
        }
    }
    const schema: number = snapshot?.schemaVersion ?? 0;
    return paintFirstScreen(opts, s, tail, snapshot, schema, tailTurns);
}

/** Gave up on the first screen: the usual open runs next. `fallback_at` says when, `fallback` why. */
function firstScreenFallback(opts: UseHistoryPaginationOptions, why: string): false {
    markAgentOpen(opts.blockId, "fallback_at", { fallback: why });
    return false;
}

/** Paint the first screen and start the fill; false when it fell back to the usual open. */
function paintFirstScreen(
    opts: UseHistoryPaginationOptions,
    s: HistoryState,
    tail: OpenTailResult,
    snapshot: any,
    schema: number,
    tailTurns: number | undefined,
): boolean {
    // Nothing here may leave the pane waiting: before the first dispatch the
    // usual open can still run; after it, fail open as that path does.
    let dispatched = false;
    try {
        markAgentOpen(opts.blockId, "history_read", { history_lines: tail.lines.length });
        const parsed = parseHistoryLines(tail.lines, opts.outputFormat(), opts.agentName?.(), tail.stamps, parseOptsAt(opts, tail, tail.start_line));
        markAgentOpen(opts.blockId, "parsed");

        // The same decisions the v2 restore makes below.
        const hasUsableHwm = schema >= SNAPSHOT_SCHEMA_VERSION_V2 && typeof snapshot.highWaterMark === "number" && snapshot.highWaterMark > 0;
        const sourceMatchesThisBlock =
            typeof snapshot?.sourceBlockId !== "string" || snapshot.sourceBlockId === "" || snapshot.sourceBlockId === opts.blockId;
        const restored = hasUsableHwm && (sourceMatchesThisBlock || !!opts.definitionId);
        if (schema >= SNAPSHOT_SCHEMA_VERSION_V2 && !restored && !sourceMatchesThisBlock) s.setSnapshotIsForeignBlock(true);

        if (restored) {
            batch(() => opts.model.dispatchDoc({ type: "HistoryRestored", fromSnapshot: true, nodes: parsed.nodes }));
        } else if (parsed.nodes.length > 0) {
            batch(() => opts.model.dispatchDoc({ type: "HistoryLoaded", nodes: parsed.nodes }));
        }
        dispatched = true;
        // Live records resume at the slice's end line: earlier ones are on
        // screen, later ones arrive as events (or as a gap the cursor reads).
        opts.transcriptSettle?.settle(tail.end_line === 0 ? "empty" : { stream: tail.stream, gen: tail.gen, next: tail.end_line });
        seedContextFromHistory(opts.model, parsed);
        s.contextSeeded = !!parsed.lastContext || Object.keys(parsed.reportedContextWindows).length > 0;
        if (restored) applySnapshotOverlay(opts, snapshot);

        s.setHistoryOffset(tail.start_line);
        s.gen = tail.gen;
        s.setHistoryTotal(tail.total_lines);
        opts.log(
            "history",
            `first screen: ${parsed.nodes.length} nodes from lines [${tail.start_line}, ${tail.end_line}) of ${tail.total_lines}` +
                (tail.start_line > 0 ? ` (${tail.start_line} older lines to fill)` : ""),
        );
        markAgentOpen(opts.blockId, "first_screen");
        opts.model.dispatchPane({ type: "InitReady", at: Date.now(), historyDamaged: tail.history_damaged });
        opts.onHistoryReady?.();

        const sliceBytes =
            typeof tail.start_byte === "number" && typeof tail.end_byte === "number"
                ? tail.end_byte - tail.start_byte
                : linesBytes(tail.lines);
        void fillRest(
            opts,
            s,
            tail.gen,
            planFill({
                startLine: tail.start_line,
                endLine: tail.end_line,
                sliceBytes,
                windowLines: RESTORE_WINDOW_LINES,
                restoreBytes: opts.restoreBytes?.(),
            }),
            tailTurns !== undefined,
        );
    } catch (err: any) {
        if (!s.mounted) return true;
        const reason = err?.message ?? String(err);
        if (!dispatched) {
            opts.log("history", `first screen failed (${reason}); opening the usual way`, "warn");
            return firstScreenFallback(opts, "error");
        }
        opts.log("history", `first screen failed after painting: ${reason}`, "warn");
        opts.transcriptSettle?.settle(null);
        opts.model.dispatchPane({ type: "InitFailed", at: Date.now(), reason });
        opts.onHistoryReady?.();
    }
    return true;
}

// The rest of the restore window, below the first screen: pages on idle,
// paused while the user is active or the pane hidden, ended when it closes.
// With a turn cap set, the feed keeps few turns and the first screen plus
// scrolling up is enough.
async function fillRest(opts: UseHistoryPaginationOptions, s: HistoryState, gen: string, plan: ReturnType<typeof planFill>, turnCapped: boolean): Promise<void> {
    const began = performance.now();
    if (!plan || turnCapped) {
        markAgentOpen(opts.blockId, "rest_loaded", { rest_pages: 0 });
        endHistoryLoad(opts.blockId);
        nameRowsStillUnnamed(opts, s);
        return;
    }
    let fillBytes = 0;
    const holding = () => opts.fillPaused?.() === true || msSinceLastInput() < FILL_QUIET_MS;
    s.filling = true;
    const out = await runHistoryFill({
        plan,
        pageLines: OLDER_PAGE_LINES,
        offset: s.historyOffset,
        page: async (maxLines) => {
            try {
                const budget = Number.isFinite(plan.budgetBytes) ? Math.max(1, plan.budgetBytes - fillBytes) : undefined;
                const read = () => exclusive(s, () => fetchOlderPage(opts, s, maxLines, { expectGen: gen, tailBytes: budget, alignFloor: plan.floorLine, unloadResults: true }));
                // A hidden pane's page can wait behind other panes' pages: by its turn the pane may have been shown and scrolled
                // up, or the person may be typing, and a prepend then would move what they read. The loop looks again instead.
                let held = false;
                const page = await (opts.fillHidden?.()
                    ? hiddenFill.run(async () => {
                          if (!s.mounted) return null;
                          held = holding();
                          return held ? null : read();
                      })
                    : read());
                if (held) return { lines: 0, bytes: 0, held: true };
                if (!page) return null;
                fillBytes += page.bytes;
                return { lines: page.lines, bytes: page.bytes, last: page.trimmed };
            } catch (err: any) {
                opts.log("history", `background history load failed: ${err?.message ?? String(err)}`, "warn");
                return null;
            }
        },
        stopped: () => !s.mounted,
        holding,
        idle: whenIdle,
        wait: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
    });
    s.filling = false;
    const took = Math.round(performance.now() - began);
    opts.log("history", `background fill ${out.outcome}: ${out.pages} pages, ${out.lines} lines, ${out.bytes} bytes in ${took} ms`);
    markAgentOpen(opts.blockId, "rest_loaded", { rest_pages: out.pages, rest_lines: out.lines });
    logAgentOpenRest(opts.blockId, out.outcome, { pages: out.pages, lines: out.lines, bytes: out.bytes, ms: took });
    // The history is as loaded as it will be: tool chunks the pane held for tools it still lacks are dropped.
    endHistoryLoad(opts.blockId);
    nameRowsStillUnnamed(opts, s);
}

/** Restore from the agent's saved snapshot; true when that finished the open (or the pane closed), false to read the transcript. */
async function restoreFromSnapshot(opts: UseHistoryPaginationOptions, s: HistoryState): Promise<boolean> {
    try {
        const stateResp = await RpcApi.AgentSessionReadCommand(TabRpcClient, {
            definition_id: opts.definitionId,
        }, { timeout: 5000 });
        if (!s.mounted) return true;
        if (stateResp.content) {
            const snapshot = JSON.parse(stateResp.content);

            // --- Schema v2: overlay only, reconstruct nodes from NDJSON ---
            // Taken only for a SAME-BLOCK reopen with a usable high-water mark:
            //
            //  - hwm>0: `writeSnapshotNow` defaults hwm=0 when the line-count RPC
            //    fails at write time; treating hwm=0 as "empty session" would
            //    render a blank pane and hide on-disk history, so hwm<=0 falls
            //    through to the NDJSON replay (which re-derives the count).
            //  - sourceBlockId === opts.blockId: the durable NDJSON history is
            //    per-block, but the snapshot is agent-anchored (shared across all
            //    of an agent's blocks). When a *new* block opens for the same
            //    agent (cross-block "structural continuation"), this block's own
            //    output is empty, so we must NOT read it as if it were the source.
            //    Cross-block continuation needs a unified per-agent log; until
            //    that lands (follow-up to PR #1361) we fall through to NDJSON
            //    replay on this block rather than restore a fragmented/blank view.
            const hasUsableHwm = (snapshot?.schemaVersion ?? 0) >= SNAPSHOT_SCHEMA_VERSION_V2
                && typeof snapshot.highWaterMark === "number"
                && snapshot.highWaterMark > 0;
            const sourceMatchesThisBlock = typeof snapshot.sourceBlockId !== "string"
                || snapshot.sourceBlockId === ""
                || snapshot.sourceBlockId === opts.blockId;
            // A genuine cross-block continuation (a NEW block opened for the same
            // agent definition, after the block that wrote this snapshot) can also
            // take the fast path below when a definitionId is available: `Blockfile
            // LineCountCommand`/`BlockfileReadRangeCommand` resolve to the agent's
            // GLOBAL output zone by THIS block's own `agentId` meta
            // (`global_output_source`, server/app_api/mod.rs) — not by the
            // snapshot's recorded sourceBlockId — so scoping those reads to
            // opts.blockId already returns the full cross-block history. Without a
            // definitionId there's no way to resolve the write-side mirror, so that
            // case still falls through to NDJSON replay below. Closes #1397.
            const v2SameBlock = hasUsableHwm && (sourceMatchesThisBlock || !!opts.definitionId);
            if (v2SameBlock) {
                // NOT calling setSnapshotIsForeignBlock(true) here, even when the
                // snapshot isn't sourced from this exact block: that flag means
                // "this pane has no real continuity, never let it write" — true
                // for the legacy fallback below (no definitionId, falls through to
                // NDJSON on an empty block), but no longer true here. This branch
                // just successfully restored the FULL history via the global zone
                // (widenedHighWaterMark's probe) and applied the snapshot's
                // documentState overlay (applySnapshotOverlay), so this pane's
                // live state now correctly reflects the ongoing conversation —
                // exactly like a same-block reopen. Suppressing writes here
                // would silently stop persisting collapsed/pinned nodes, scroll
                // position and filter for every cross-block continuation.
                await restoreV2Snapshot(opts, s, snapshot);
                return true;
            }
            if ((snapshot?.schemaVersion ?? 0) >= SNAPSHOT_SCHEMA_VERSION_V2) noteUnusedV2Snapshot(opts, s, snapshot);

            opts.log(
                "history",
                `snapshot schema mismatch (got v${snapshot?.schemaVersion}); falling back to NDJSON replay`,
                "warn",
            );
        }
    } catch (err: any) {
        // Most common: snapshot doesn't exist yet — silent fall-through.
        // Anything else logs but still falls through to NDJSON.
        const reason = err?.message ?? String(err);
        if (!/not\s*found|no\s*such|enoent/i.test(reason)) {
            opts.log("history", `snapshot read failed: ${reason}; falling back to NDJSON replay`, "warn");
        }
        if (!s.mounted) return true;
    }
    return false;
}

async function restoreV2Snapshot(opts: UseHistoryPaginationOptions, s: HistoryState, snapshot: any): Promise<void> {
    const hwm = await widenedHighWaterMark(opts, s, snapshot);
    if (hwm === null) return;
    const windowStart = Math.max(0, hwm - RESTORE_WINDOW_LINES);
    const tailTurns = opts.restoreTurns?.();
    const tailBytes = opts.restoreBytes?.();
    const rangeResp = await RpcApi.BlockfileReadRangeCommand(TabRpcClient, {
        block_id: opts.blockId,
        filename: "output",
        offset: windowStart,
        limit: hwm - windowStart,
        ...(tailTurns ? { tail_turns: tailTurns } : {}),
        ...(tailBytes ? { tail_bytes: tailBytes } : {}),
    }, { timeout: 30_000 });
    if (!s.mounted) return;
    // Where the returned lines start: the backend trims to
    // the last `tail_turns` turns and to `tail_bytes`, and
    // says where they begin (an older srv ignores both
    // fields and returns the window).
    const readStart = typeof rangeResp.offset === "number" ? rangeResp.offset : windowStart;
    markAgentOpen(opts.blockId, "history_read", { history_lines: rangeResp.lines?.length ?? 0 });
    const parsed = await parseHistoryLinesInSlices(rangeResp.lines ?? [], opts.outputFormat(), opts.agentName?.(), rangeResp.stamps, parseOptsAt(opts, rangeResp, readStart));
    if (!s.mounted) return;
    const { nodes } = parsed;
    markAgentOpen(opts.blockId, "parsed");
    batch(() => opts.model.dispatchDoc({ type: "HistoryRestored", fromSnapshot: true, nodes }));
    // Right after the dispatch, before anything else can
    // run: live records must land after these nodes.
    opts.transcriptSettle?.settle(historyPin(readStart, rangeResp));
    // Hydrate the composer strip's context meter from the
    // resumed conversation's last main-agent call instead of
    // leaving it blank until the first live turn — see
    // PLAN_PANE_REOPEN_SESSION_RESUME_AND_STATS_BAR_2026_07_10.
    seedContextFromHistory(opts.model, parsed);
    // Apply DocumentState + pane overlay via caller callback.
    applySnapshotOverlay(opts, snapshot);
    const ds = snapshot.documentState;
    // Trust the backend's reported total over the snapshot's hwm:
    // `rangeResp.total` is the line count the backend can actually
    // serve (clamped to its ring-buffer window), so load-older never
    // asks for offsets below the floor. See the invariant at the
    // NDJSON replay path below.
    const available = typeof rangeResp.total === "number" ? rangeResp.total : hwm;
    const clampedStart = Math.min(readStart, available);
    s.setHistoryOffset(clampedStart);
    s.gen = rangeResp.gen;
    s.setHistoryTotal(available);
    nameRowsFromBelow(opts, s, nodes, readStart, rangeResp.gen);
    opts.log(
        "history",
        `v2 restore: ${nodes.length} nodes from lines [${clampedStart}, ${available})` +
        (clampedStart > 0 ? ` (${clampedStart} older lines available via load-older)` : "") +
        (ds?.collapsedNodeIds?.length ? `, ${ds.collapsedNodeIds.length} collapsed` : ""),
    );
    opts.model.dispatchPane({ type: "InitReady", at: Date.now(), historyDamaged: rangeResp.history_damaged });
    opts.onHistoryReady?.();
}

/** The stored mark, widened to the live count when another block wrote it; null when the pane closed meanwhile. */
async function widenedHighWaterMark(opts: UseHistoryPaginationOptions, s: HistoryState, snapshot: any): Promise<number | null> {
    // needsHwmWidening: true whenever the stored highWaterMark was NOT
    // captured by this exact block's own local line count — covers BOTH
    // the agent-anchored case (sourceBlockId is "" /missing) AND a
    // genuine cross-block continuation (sourceBlockId is a different
    // concrete block id). Deliberately NOT `!sourceMatchesThisBlock`:
    // that flag treats agent-anchored as "matches", which would skip
    // this widening probe for the common same-block-reopen-after-
    // agent-anchored-write case and let a stale highWaterMark cap
    // restored history — reagent P1, caught after the first fix.
    const needsHwmWidening = snapshot.sourceBlockId !== opts.blockId;
    // The stored highWaterMark was written by something other than
    // THIS exact block's own local line count and can be far smaller
    // than the global zone (e.g. hwm=15 from a short accidental session
    // while the real conversation has 5000+ lines). Re-derive the live
    // count via line_count, which transparently returns the global-zone
    // total. Only take the larger value so a genuinely new/short agent
    // (hwm=5, live=5) isn't widened.
    let hwm: number = snapshot.highWaterMark;
    if (needsHwmWidening) {
        try {
            const liveCount = await RpcApi.BlockfileLineCountCommand(TabRpcClient, {
                block_id: opts.blockId,
                filename: "output",
            }, { timeout: 5000 });
            if (!s.mounted) return null;
            const liveHwm = liveCount?.count ?? 0;
            if (liveHwm > hwm) {
                opts.log("history", `v2 cross-channel: hwm ${hwm} → ${liveHwm} (global zone)`);
                hwm = liveHwm;
            }
        } catch {
            // soft fail — proceed with stored hwm
        }
    }
    return hwm;
}

/** A v2 snapshot the fast path skipped: say why, and mark a foreign block's pane so it never writes. */
function noteUnusedV2Snapshot(opts: UseHistoryPaginationOptions, s: HistoryState, snapshot: any): void {
    // v2+ snapshot we deliberately didn't fast-path (v2SameBlock was
    // false above): either hwm<=0 (write-time count failure), or a
    // cross-block continuation with no definitionId to resolve the
    // global zone through (legacy/picker callers only — #1397's fix
    // covers every definitionId-bearing caller above). Don't render
    // empty — fall through to NDJSON replay on this block.
    const crossBlock = typeof snapshot.sourceBlockId === "string"
        && snapshot.sourceBlockId !== ""
        && snapshot.sourceBlockId !== opts.blockId;
    if (crossBlock) {
        // Mark this pane as a transient cross-block viewer so the
        // caller suppresses snapshot writes — otherwise it would
        // clobber the agent-anchored snapshot that still references
        // the block holding the real conversation.
        s.setSnapshotIsForeignBlock(true);
    }
    opts.log(
        "history",
        crossBlock
            ? "v2 snapshot is from another block and no definitionId is available to resolve it; falling back to NDJSON replay"
            : "v2 snapshot has no usable highWaterMark; falling back to NDJSON replay",
        "warn",
    );
}

// The usual open: the count, then the newest page. A retriable failure
// gets a few more tries before the pane gives up; giving up shows
// HistoryLoadFailedBanner instead of an empty pane with no word why.
async function loadUsualHistory(opts: UseHistoryPaginationOptions, s: HistoryState): Promise<void> {
    for (let attempt = 0; ; attempt++) {
        try {
            const countResp = await RpcApi.BlockfileLineCountCommand(TabRpcClient, {
                block_id: opts.blockId,
                filename: "output",
            }, { timeout: 5000 });
            if (!s.mounted) return;

            const total = countResp?.count ?? 0;
            if (total === 0) {
                opts.transcriptSettle?.settle("empty");
                opts.model.dispatchPane({
                    type: "InitReady",
                    at: Date.now(),
                    historyDamaged: countResp?.history_damaged,
                });
                opts.onHistoryReady?.();
                return;
            }

            const offset = Math.max(0, total - PAGE_SIZE);
            const limit = total - offset;

            const rangeResp = await RpcApi.BlockfileReadRangeCommand(TabRpcClient, {
                block_id: opts.blockId,
                filename: "output",
                offset,
                limit,
            }, { timeout: 15000 });
            if (!s.mounted) return;
            markAgentOpen(opts.blockId, "history_read", { history_lines: rangeResp.lines?.length ?? 0 });

            const parsed = await parseHistoryLinesInSlices(rangeResp.lines ?? [], opts.outputFormat(), opts.agentName?.(), rangeResp.stamps, parseOptsAt(opts, rangeResp, rangeResp.offset ?? offset));
            if (!s.mounted) return;
            const { nodes } = parsed;
            markAgentOpen(opts.blockId, "parsed");
            if (nodes.length > 0) {
                batch(() => opts.model.dispatchDoc({ type: "HistoryLoaded", nodes }));
            }
            opts.transcriptSettle?.settle(historyPin(offset, rangeResp));
            // See the v2-restore branch above for rationale.
            seedContextFromHistory(opts.model, parsed);

            // `resp.total` from the backend is the actual available
            // line count clamped to the event ring buffer window —
            // NOT the all-time session:line_count meta. Use it so
            // the frontend never asks for offsets the backend can't
            // serve.
            const available = rangeResp.total ?? total;
            s.setHistoryOffset(offset);
            s.gen = rangeResp.gen;
            s.setHistoryTotal(available);
            nameRowsFromBelow(opts, s, nodes, offset, rangeResp.gen);

            opts.log("history", `loaded ${nodes.length} of ${available} previous messages`);
            opts.model.dispatchPane({
                type: "InitReady",
                at: Date.now(),
                historyDamaged: rangeResp.history_damaged || countResp?.history_damaged,
            });
            opts.onHistoryReady?.();
            return;
        } catch (err: any) {
            if (!s.mounted) return;
            const reason = err?.message ?? String(err);
            const wait = HISTORY_RETRY_MS[attempt];
            if (wait !== undefined && isRetriableHistoryError(reason)) {
                opts.log("history", `could not load history (${reason}); trying again in ${wait} ms`, "warn");
                await new Promise((resolve) => setTimeout(resolve, wait));
                if (!s.mounted) return;
                continue;
            }
            failHistoryLoad(opts, s, reason);
            return;
        }
    }
}

/** Give up on the history: the pane opens empty and can still send. */
function failHistoryLoad(opts: UseHistoryPaginationOptions, s: HistoryState, reason: string): void {
    s.setOpenFailed(true);
    // Non-fatal — fresh session or backend not ready yet.
    // Surface the failure to the reducer so it can gate
    // turn-start and the UI can render an error state, then
    // flip to ready so the user can still send (best-effort).
    opts.log("history", `could not load history: ${reason}`, "warn");
    opts.transcriptSettle?.settle(null);
    // Surface the failure for diagnostics. The reducer's
    // TurnStart guard treats `InitFailed` as fail-open (only
    // `InitPending` blocks sends), so no follow-up InitReady
    // is needed — the user can still send.
    opts.model.dispatchPane({
        type: "InitFailed",
        at: Date.now(),
        reason,
    });
    opts.onHistoryReady?.();
}
