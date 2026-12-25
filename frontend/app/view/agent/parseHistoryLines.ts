// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * parseHistoryLines — batch-parse a slice of persisted NDJSON lines into
 * DocumentNodes using the same pipeline as useAgentStream.
 *
 * This is a pure function (no signals, no side-effects) so it can be called
 * from onMount without touching SolidJS reactivity.
 */

import { contextCompactedNodeId } from "./compact-boundary";
import { CompactionSummaryTracker } from "./context-delivery";
import { interceptFrame, type FrameSink } from "./frame-intercepts";
import { createTranslator } from "./providers/translator-factory";
import { translateFrame } from "./providers/translate-frame";
import { writtenInContainer } from "./providers/translator";
import { sessionOutcomeNodeId } from "@/app/store/agent-document/session-outcome";
import { buildMemoryInjectedNode, supersededCard } from "./memory-injected";
import { ClaudeCodeStreamParser } from "./stream-parser";
import { mainAgentUsage, readsMainAgentUsage } from "./main-agent-usage";
import { contextReaderFor, type ContextReader } from "./context-reader";
import { pageClock, type PassClock } from "./search/transcript-index";
import { reportedContextWindowsFromResult } from "@/app/store/agent-pane-state/context-reading";
import type { ContextCompactedNode, DocumentNode, SessionOutcomeNode } from "../../agent-model/types";

/**
 * The context size a transcript ends on: the main agent's last API call's whole
 * prompt (fresh + cache creation + cache read) and the model it ran on. None
 * after a compaction until the next call. Never a `result`'s usage, which sums
 * every call of the turn
 * (docs/reports/REPORT_AGENT_PANE_CONTEXT_METER_2026_10_05.md §2).
 */
export interface HistoryContext {
    tokens: number;
    model: string | null;
    /** The line's receive stamp (unix ms), when the backend has one. */
    at: number | null;
}

export interface ParsedHistory {
    nodes: DocumentNode[];
    /** See `HistoryParser.lastContext`. Seeds the context meter at mount. */
    lastContext: HistoryContext | null;
    /** See `HistoryParser.reportedContextWindows`. */
    reportedContextWindows: Record<string, number>;
}

/**
 * Parse an array of raw NDJSON lines (as stored in the "output" blockfile)
 * and return the resulting DocumentNodes.
 *
 * @param lines        Raw text lines from blockfile:read_range
 * @param outputFormat Provider output format string (e.g. "claude-stream-json")
 * @param agentName    This pane's agent name (`block.meta.agentName`).
 *                     Threaded to `parser.setAgentId` so jekt direction
 *                     detection works during replay — an echoed outgoing jekt
 *                     (FROM == this agent) must rebuild as an outgoing bubble.
 *                     Optional; missing name falls back to "incoming".
 * @param stamps       Receive-time stamps (unix ms) parallel to `lines`, from
 *                     the backend's `output.tsidx` sidecar (`stamps` on
 *                     blockfile:read_range). Used to timestamp replayed nodes
 *                     whose wire frames carry no time of their own — a wire
 *                     timestamp always wins over the batch stamp. 0 entries
 *                     and an absent array both mean "unknown" and leave the
 *                     node unstamped (never 0 → never a 1970 hover). Spec:
 *                     SPEC_AGENT_PANE_SESSION_SCOPED_SCROLLBACK_AND_AGENT_HISTORY_VIEW_2026_08_09.md §4.4.
 * @returns            Ordered DocumentNodes (deduped by node id) plus the
 *                      context the window ends on and the context windows
 *                      its `result` frames reported.
 */
export function parseHistoryLines(
    lines: string[],
    outputFormat: string,
    agentName?: string,
    stamps?: number[],
    opts?: HistoryParserOptions
): ParsedHistory {
    const parser = new HistoryParser(outputFormat, agentName, opts);
    parser.feed(lines, stamps);
    return parsedBy(parser);
}

function parsedBy(parser: HistoryParser): ParsedHistory {
    return {
        nodes: parser.nodes,
        lastContext: parser.lastContext,
        reportedContextWindows: parser.reportedContextWindows,
    };
}

/** How many lines `parseHistoryLinesInSlices` parses at a time, and how long it holds the page before it yields. */
const SLICE_LINES = 200;
const SLICE_MS = 8;

/**
 * `parseHistoryLines` that lets the page take input and draw between runs of lines: a pane's first read can be
 * thousands of lines and tens of MB, and one pass held every pane for its length (#49429). The nodes are those of one
 * pass (`HistoryParser`).
 */
export async function parseHistoryLinesInSlices(
    lines: string[],
    outputFormat: string,
    agentName?: string,
    stamps?: number[],
    opts?: HistoryParserOptions,
    clock: PassClock = pageClock
): Promise<ParsedHistory> {
    const parser = new HistoryParser(outputFormat, agentName, opts);
    let began = clock.now();
    for (let at = 0; at < lines.length; at += SLICE_LINES) {
        if (at > 0 && clock.now() - began >= SLICE_MS) {
            await clock.yieldNow();
            began = clock.now();
        }
        parser.feed(lines.slice(at, at + SLICE_LINES), stamps?.slice(at, at + SLICE_LINES));
    }
    return parsedBy(parser);
}

interface HistoryParserOptions {
    /**
     * Materialize `resumed` session outcomes as nodes. False (default)
     * for the working view (§3.5 demotion); true for the Agent History
     * view, where process-restart landmarks are useful context (§4.1).
     */
    includeResumedOutcomes?: boolean;
    /**
     * Called for every `system` frame with the line's receive-time stamp
     * (undefined when unknown). Lets the caller read facts that are not
     * document nodes — today, background-task ends for the Activity Dock
     * (agent-model/task-outcomes.ts).
     */
    onTaskFrame?: (frame: Record<string, unknown>, at: number | undefined) => void;
    /**
     * Where `lines[0]` sits in the transcript, when known: each tool node
     * built from a tool_result records its line, so the pane can unload the
     * result and read it back
     * (SPEC_AGENT_PANE_TOOL_RESULT_UNLOADING_2026_10_01.md §3.2).
     */
    source?: { stream: string; gen: string; firstLine: number };
    /**
     * The transcript line `lines[0]` is. When set, a node's counter id is
     * built from its own line (`node_L<line>_<k>`) instead of a count from
     * wherever this parse started, which moves as the conversation grows and
     * repeats on every older page: ids are then unique across pages (an older
     * page's messages used to collide and be dropped) and the same on every
     * reload (saved collapsed rows and a scroll anchor find their node).
     * SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13.md §2.
     */
    idFirstLine?: number;
    /** The transcript generation the lines belong to, when known: part of those ids. */
    idGen?: string;
}

/** `translator`'s events for `rawEvent`, with `parser` told whether a container agent wrote the record (`writtenInContainer`). */
function translateAs(parser: ClaudeCodeStreamParser, translator: ReturnType<typeof createTranslator>, rawEvent: unknown) {
    parser.setFromContainer(writtenInContainer(rawEvent));
    return translateFrame(translator, rawEvent);
}

/**
 * Stamps a freshly-created node from its line's batch time when the wire frame carried no usable timestamp of its
 * own. A jekt's timestamp is a required number its consumers add to, so one with no marker TS and no batch stamp
 * (parsed without a sidecar) gets the load time, as it did before replays took the marker's.
 */
function stampNode(node: DocumentNode, stampMs: number | undefined): DocumentNode {
    const ts = (node as { timestamp?: number }).timestamp;
    if (ts != null && ts !== 0) return node;
    if (stampMs != null) return { ...node, timestamp: stampMs } as DocumentNode;
    return node.type === "jekt_message" ? { ...node, timestamp: Date.now() } : node;
}

/**
 * `parseHistoryLines`, resumable: one translator + parser whose state
 * carries across `feed` calls, so lines appended later continue open
 * text/thinking runs and pending tools, and counter ids never collide.
 * Feeding a range in any number of chunks yields exactly the nodes of one
 * `parseHistoryLines` over the whole range. The History tab tails the
 * transcript through one of these (spec §6.9, "History follows the
 * transcript").
 */
export class HistoryParser {
    // isReplay: true — thinking/tool_call events carry no wire timestamp of
    // their own, so stamping Date.now() here would show every replayed
    // clump/call as "just now" (reagent P2 on PR #2392). See
    // ClaudeCodeStreamParser's isReplay doc comment.
    private readonly translator: ReturnType<typeof createTranslator>;
    readonly parser = new ClaudeCodeStreamParser({ isReplay: true });
    /** Pairs each compact_boundary with Claude Code's summary frame after it.
     *  A field, not a local: the two can straddle a history page. */
    readonly compactionSummaries = new CompactionSummaryTracker();
    /** Ordered, deduped by id. Same-id events replace in place. */
    readonly nodes: DocumentNode[] = [];
    // Same-id events update IN PLACE rather than first-wins.
    // The previous "skip if seen" rule dropped legitimate state
    // transitions during replay — most importantly, a `tool_result`
    // arriving after its `tool_call` would be discarded, leaving the
    // tool stuck at `status: "running"` on the rendered page even
    // though it completed successfully. Codex P1 on PR #1104. Streaming
    // markdown/thinking deltas also share an id; same rule means the
    // accumulated tail (the last delta containing the full text) wins,
    // which is the same end state the live stream produces.
    private readonly indexById = new Map<string, number>();
    /**
     * The context the lines fed so far end on (`HistoryContext`): the last
     * main-agent API call — read the same way as live (`mainAgentUsage`:
     * `message_start` or `assistant`, subagents' lines ignored). Reset to null
     * at a compaction (the next call reports the new size) and at a `fresh`
     * session boundary (#2507): the fresh model has none of the old session's
     * tokens, so only post-boundary usage may seed the meter.
     */
    lastContext: HistoryContext | null = null;
    /** The main agent's model as of the last call seen, across boundaries —
     *  a compaction's reading is measured on it. */
    private lastModel: string | null = null;
    /** A real compaction card replayed above whose `contextAfter` the next
     *  main-agent call fills in. */
    private awaitingCompactionSize: ContextCompactedNode | null = null;
    /** The stream carries Claude Code's per-call usage (`readsMainAgentUsage`). */
    private readonly readsUsage: boolean;
    /** A provider's own context reports (context-reader.ts). */
    private readonly contextReader: ContextReader;
    /** Context windows the lines' `result` frames reported
     *  (`modelUsage[*].contextWindow`), later frames winning. */
    reportedContextWindows: Record<string, number> = {};
    /** Lines fed so far, for `idFirstLine` across `feed` calls. */
    private linesFed = 0;

    constructor(
        outputFormat: string,
        agentName?: string,
        private readonly opts?: HistoryParserOptions
    ) {
        this.translator = createTranslator(outputFormat, { replay: true });
        this.readsUsage = readsMainAgentUsage(outputFormat);
        this.contextReader = contextReaderFor(outputFormat);
        if (agentName) this.parser.setAgentId(agentName);
    }

    /**
     * Parse more lines, in order, after everything fed so far. `stamps` are
     * receive-time stamps (unix ms) parallel to `lines`; see
     * `parseHistoryLines`. Returns the ids of nodes added or replaced.
     */
    feed(lines: string[], stamps?: (number | undefined)[]): Set<string> {
        const { translator, parser, indexById, opts, nodes } = this;
        const changed = new Set<string>();
        const put = (node: DocumentNode, existing: number | undefined): void => {
            if (existing != null) nodes[existing] = node;
            else {
                indexById.set(node.id, nodes.length);
                nodes.push(node);
            }
            changed.add(node.id);
        };

        // Batch receive-time for line i, or undefined when unknown. 0 is the
        // backend's "unknown" sentinel and must never leak onto a node (§4.4
        // sentinel hygiene — hover gates on `!= null` and would render 1970).
        const stampFor = (i: number): number | undefined => {
            const s = stamps?.[i];
            return typeof s === "number" && s > 0 ? s : undefined;
        };
        const stampIfMissing = stampNode;
        // Jekts the parser held while a text/thinking block streamed, released
        // once it ended — placed before the releasing event's node, as live
        // (SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28.md §2.2).
        const putReleased = (): void => {
            for (const released of parser.drainReleased()) put(stampIfMissing(released, stampFor(lineIdx)), indexById.get(released.id));
        };
        // An in-place same-id replacement (tool_call → tool_result, accumulated
        // text deltas) must not wipe the stamp the node got when it was first
        // created — the replacement event is typically timestamp-less too.
        const carryTimestamp = (prior: DocumentNode, replacement: DocumentNode): DocumentNode => {
            const rts = (replacement as { timestamp?: number }).timestamp;
            if (rts != null && rts !== 0) return replacement;
            const pts = (prior as { timestamp?: number }).timestamp;
            if (pts == null || pts === 0) return replacement;
            return { ...replacement, timestamp: pts } as DocumentNode;
        };

        // The current line, for the sink below.
        let lineIdx = 0;
        const sink: FrameSink = {
            node: (node) => put(node, indexById.get(node.id)),
            placeReleased: putReleased,
            compactBoundary: (data, raw) => {
                // The last call before a compaction measures a conversation
                // that no longer exists, and the boundary's post_tokens is not
                // the new size (summary messages only, no system prompt or
                // tools): nothing to seed until the next call.
                this.lastContext = null;
                if (!data) return;
                const parsedTs = typeof raw.timestamp === "string" ? Date.parse(raw.timestamp) : NaN;
                const node: ContextCompactedNode = {
                    type: "context_compacted",
                    // The live path's id (compact-boundary.ts), so the same
                    // boundary seen live and replayed merges into one node.
                    id: contextCompactedNodeId(data),
                    tokensBefore: data.preTokens,
                    tokensAfter: data.postTokens,
                    // Wire timestamp wins; batch stamp fills the timestamp-less
                    // case; 0 only when neither exists (type requires number).
                    timestamp: Number.isNaN(parsedTs) ? (stampFor(lineIdx) ?? 0) : parsedTs,
                    source: "real",
                    trigger: data.trigger,
                    durationMs: data.durationMs,
                };
                put(node, indexById.get(node.id));
                this.awaitingCompactionSize = node;
            },
            sessionOutcome: (data, raw) => {
                if (data && data.outcome === "fresh") {
                    // The next call belongs to the fresh conversation, not to a
                    // compaction card above this boundary (a resumed one
                    // continues the same conversation, so its call still does).
                    this.awaitingCompactionSize = null;
                    // Usage seen before this boundary belongs to the old
                    // session, which the fresh model has none of; only
                    // post-boundary usage may seed the meter (#2507).
                    this.lastContext = null;
                }
                // `resumed` outcomes are demoted out of the working transcript
                // (SPEC_AGENT_PANE_SESSION_SCOPED_SCROLLBACK_AND_AGENT_HISTORY_VIEW
                // _2026_08_09.md §3.5): a confirmed resume fires on
                // user-invisible process recycles and its persisted line lands
                // AFTER the first post-resume exchange.
                if (data && (data.outcome !== "resumed" || opts?.includeResumedOutcomes)) {
                    const parsedTs = typeof raw.timestamp === "string" ? Date.parse(raw.timestamp) : NaN;
                    const node: SessionOutcomeNode = {
                        type: "session_outcome",
                        id: sessionOutcomeNodeId(data),
                        outcome: data.outcome,
                        attemptedSid: data.attemptedSid,
                        actualSid: data.actualSid,
                        continued: data.continued,
                        timestamp: Number.isNaN(parsedTs) ? (stampFor(lineIdx) ?? 0) : parsedTs,
                    };
                    put(node, indexById.get(node.id));
                }
            },
            memoryInjected: (raw) => {
                parser.flushPending();
                putReleased();
                // A fallback re-delivery's card (CD2b) stands for its hidden
                // message. srv writes it right after that message's own line,
                // whose row (the reply under it stays hidden) it replaces; a
                // card ahead of its message marks the echo to come instead.
                if ((raw as { fallback?: unknown }).fallback === true) {
                    const card = buildMemoryInjectedNode(raw, { now: stampFor(lineIdx) ?? 0 });
                    const last = nodes.length - 1;
                    if (card && nodes[last]?.type === "memory_reinjection") {
                        indexById.delete(nodes[last].id);
                        nodes[last] = card;
                        indexById.set(card.id, last);
                        changed.add(card.id);
                        return;
                    }
                    parser.noteFallbackCard();
                }
                const node = buildMemoryInjectedNode(raw, { now: stampFor(lineIdx) ?? 0 });
                if (!node) return;
                const replaced = indexById.has(node.id) ? undefined : supersededCard(nodes, node);
                if (replaced) {
                    put({ ...node, id: replaced.id }, indexById.get(replaced.id));
                } else {
                    put(node, indexById.get(node.id));
                }
            },
        };

        const source = opts?.source;
        const idFirstLine = opts?.idFirstLine;
        const linesBefore = this.linesFed;
        this.linesFed += lines.length;
        for (lineIdx = 0; lineIdx < lines.length; lineIdx++) {
            const line = lines[lineIdx];
            const trimmed = line.trim();
            if (!trimmed || !trimmed.startsWith("{")) continue;
            parser.setSourceLine(source ? { stream: source.stream, gen: source.gen, line: source.firstLine + linesBefore + lineIdx } : null);
            parser.setIdLine(idFirstLine != null ? idFirstLine + linesBefore + lineIdx : null, opts?.idGen);

            let rawEvent: any;
            try {
                rawEvent = JSON.parse(trimmed);
            } catch {
                // Corrupt line — skip silently (same as useAgentStream behaviour)
                continue;
            }

            // Handle stderr events (unlikely in persisted history, but be safe)
            if (rawEvent.type === "stderr") continue;

            // Observe only, like the live path's usage read in
            // useAgentStream.ts — the frame still flows through everything
            // below.
            if (this.readsUsage) {
                const usage = mainAgentUsage(rawEvent);
                if (usage?.kind === "in") {
                    if (usage.model) this.lastModel = usage.model;
                    if (this.awaitingCompactionSize) {
                        const card = { ...this.awaitingCompactionSize, contextAfter: usage.input };
                        put(card, indexById.get(card.id));
                        this.awaitingCompactionSize = null;
                    }
                    this.lastContext = { tokens: usage.input, model: this.lastModel, at: stampFor(lineIdx) ?? null };
                }
                const windows = reportedContextWindowsFromResult(rawEvent);
                if (windows) this.reportedContextWindows = { ...this.reportedContextWindows, ...windows };
            }
            const reported = this.contextReader.observe(rawEvent);
            if (reported) {
                if (reported.model) this.lastModel = reported.model;
                if (reported.window != null && this.lastModel) {
                    this.reportedContextWindows = { ...this.reportedContextWindows, [this.lastModel]: reported.window };
                }
                this.lastContext = { tokens: reported.tokens, model: this.lastModel, at: stampFor(lineIdx) ?? null };
            }

            // Observe only — the frame still flows through everything below.
            // Replay is the path that needs this: the persisted stream is the
            // one place a finished background task's end is still recorded
            // when this pane is opened on an instance whose registry never
            // saw it (agent-model/task-outcomes.ts).
            if (rawEvent.type === "system" && opts?.onTaskFrame) opts.onTaskFrame(rawEvent, stampFor(lineIdx));

            // The intercepts the live path runs too, in the same order
            // (frame-intercepts.ts).
            if (interceptFrame(rawEvent, this, sink, stampFor(lineIdx))) continue;

            // Translate provider-specific envelope → StreamEvent[]
            const streamEvents = translateAs(parser, translator, rawEvent);

            for (const event of streamEvents) {
                if (event.type === "session_end") {
                    // The turn ended: a jekt held for its last block goes out
                    // now, and the next turn's text starts a node of its own.
                    parser.endTurn();
                    putReleased();
                    // Its stats are the turn's totals — every call summed —
                    // and are deliberately NOT a context size; the meter's
                    // seed is `lastContext` above.
                    continue;
                }
                const node = parser.parseLine(JSON.stringify(event));
                putReleased(); // before `node`, as live
                if (!node) continue;
                const existing = indexById.get(node.id);
                // Replace at the original position so insertion order
                // tracks where the id first appeared (which is where
                // the live render would have placed it).
                put(
                    existing != null ? carryTimestamp(nodes[existing], node) : stampIfMissing(node, stampFor(lineIdx)),
                    existing
                );
            }
        }

        // A batch can end mid-block (the turn was still running). Live streaming
        // then continues on a different parser, so a jekt still held here would
        // never be shown: release it at the end of every batch.
        parser.releaseHeld();
        putReleased();
        parser.setSourceLine(null);
        return changed;
    }
}
