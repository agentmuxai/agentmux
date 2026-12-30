// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PermissionRequestEvent, SessionStats, StreamEvent } from "../../../agent-model/types";
import { DrawnWords } from "./drawn-words";
import { deviceOrigin, originFields, type OutputTranslator } from "./translator";

/** The text of a non-empty content-block array made only of `{type:"text",
 *  text}` blocks, joined by a blank line; null for anything else. */
function textOfContentBlocks(content: unknown): string | null {
    if (!Array.isArray(content) || content.length === 0) return null;
    const texts: string[] = [];
    for (const b of content) {
        if (!b || typeof b !== "object" || (b as { type?: unknown }).type !== "text") return null;
        const text = (b as { text?: unknown }).text;
        if (typeof text !== "string") return null;
        texts.push(text);
    }
    return texts.join("\n\n");
}

/**
 * Translates Claude Code CLI stream-json output into StreamEvent format.
 *
 * Claude CLI (--output-format stream-json) wraps events in:
 *   {"type":"stream_event","event":{...}}
 *
 * The inner events use Anthropic's Messages API format:
 *   - message_start: may contain tool_result blocks (role:"user")
 *   - content_block_start: starts a new content block
 *   - content_block_delta: incremental content (text, thinking, tool_use input)
 *   - content_block_stop: ends a content block
 *   - message_delta: final message metadata (stop_reason, usage)
 *   - message_stop: end of message
 *   - result: final result with cost info
 *
 * Events that already match StreamEvent format are passed through directly.
 */
/** The line numbers in a Read's structured `tool_use_result`, or null for any other result. */
function readFileRange(
    structured: unknown
): { startLine: number; numLines: number; totalLines?: number; truncatedByTokenCap?: true } | null {
    const outer = structured && typeof structured === "object" ? (structured as { file?: unknown }).file : null;
    if (!outer || typeof outer !== "object") return null;
    const file = outer as Record<string, unknown>;
    const { startLine, numLines, totalLines } = file;
    if (typeof startLine !== "number" || !Number.isFinite(startLine)) return null;
    if (typeof numLines !== "number" || !Number.isFinite(numLines)) return null;
    return {
        startLine,
        numLines,
        ...(typeof totalLines === "number" && Number.isFinite(totalLines) ? { totalLines } : {}),
        ...(file.truncatedByTokenCap === true ? { truncatedByTokenCap: true as const } : {}),
    };
}

interface PatchSpan {
    start: number;
    end: number;
    added: number;
    removed: number;
}

/**
 * The changed stretches of an Edit or Write, from the CLI's `structuredPatch`
 * (unified-diff hunks), in the file as it is after the change. A hunk carries
 * three lines of context either side, so the span is the first to the last
 * `+`/`-` line, not the hunk's own bounds. Only these numbers are kept: never
 * the diff text, and never `originalFile` beside it (the whole old file).
 */
function patchSpans(structuredPatch: unknown): PatchSpan[] | null {
    if (!Array.isArray(structuredPatch)) return null;
    const spans: PatchSpan[] = [];
    for (const hunk of structuredPatch) {
        if (!hunk || typeof hunk !== "object") continue;
        const { newStart, lines } = hunk as { newStart?: unknown; lines?: unknown };
        if (typeof newStart !== "number" || !Number.isFinite(newStart) || !Array.isArray(lines)) continue;
        let line = newStart;
        let first: number | null = null;
        let last = 0;
        let added = 0;
        let removed = 0;
        for (const raw of lines) {
            const c = typeof raw === "string" ? raw[0] : "";
            if (c === "+") {
                added++;
                first ??= line;
                last = line;
                line++;
            } else if (c === "-") {
                // A removed line has no line of its own in the new file: it sits
                // where the line that follows it now is.
                removed++;
                first ??= line;
                last = Math.max(last, line);
            } else if (c !== "\\") {
                line++;
            }
        }
        if (first != null) spans.push({ start: first, end: Math.max(first, last), added, removed });
    }
    return spans;
}

/**
 * The small, kept part of a structured file result: where a Read's text sits in
 * the file, or where an Edit or Write changed it. Null for any other result.
 */
function fileResultExtras(structured: unknown): Record<string, unknown> | null {
    const range = readFileRange(structured);
    if (range) return { range };
    const s = structured && typeof structured === "object" ? (structured as Record<string, unknown>) : null;
    // A Read of a file already read and not changed since: the text is a note
    // to the model, not the file.
    if (s?.type === "file_unchanged") return { file: { kind: "unchanged" } };
    const patch = s ? patchSpans(s.structuredPatch) : null;
    if (!s || !patch) return null;
    return {
        patch,
        ...(s.type === "create" || s.type === "update" ? { writeKind: s.type } : {}),
    };
}

/** An image a tool returned, as a data URL's parts. */
export interface ResultImage {
    mediaType: string;
    data: string;
}

/** What is known about the file a Read of an image or PDF returned. */
export interface ResultFileFacts {
    kind: "image" | "pdf" | "unchanged";
    size?: number;
    width?: number;
    height?: number;
}

const finite = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);

/** Whether `whole` holds every piece, in order, as a reply holds its own fragments. */
function holdsInOrder(whole: string, pieces: string[]): boolean {
    let at = 0;
    return pieces.every((piece) => {
        const found = whole.indexOf(piece, at);
        at = found + piece.length;
        return found >= 0;
    });
}

/**
 * A result whose content blocks include an image or a document: a Read of an
 * image or PDF, or an MCP tool's screenshot. Returns its text, the images to
 * show, and what the structured result says about the file (size, and an
 * image's dimensions). A document's base64 is dropped: a PDF can be many
 * megabytes, and nothing in the pane renders it. Null when the blocks hold
 * neither an image nor a document.
 * ANALYSIS_READ_TOOL_PREVIEW_2026_10_01 §6.
 */
function mediaResultOf(content: unknown, structured: unknown): Record<string, unknown> | null {
    if (!Array.isArray(content)) return null;
    const texts: string[] = [];
    const images: ResultImage[] = [];
    let documents = 0;
    for (const b of content) {
        if (!b || typeof b !== "object") return null;
        const block = b as { type?: unknown; text?: unknown; source?: unknown };
        const source = (block.source ?? {}) as { type?: unknown; media_type?: unknown; data?: unknown };
        if (block.type === "text" && typeof block.text === "string") texts.push(block.text);
        else if (block.type === "image" && source.type === "base64" && typeof source.media_type === "string" && typeof source.data === "string")
            images.push({ mediaType: source.media_type, data: source.data });
        else if (block.type === "document") documents++;
        else return null;
    }
    if (images.length === 0 && documents === 0) return null;

    const s = structured && typeof structured === "object" ? (structured as { type?: unknown; file?: unknown }) : {};
    const f = (s.file && typeof s.file === "object" ? s.file : {}) as {
        originalSize?: unknown;
        dimensions?: { originalWidth?: unknown; originalHeight?: unknown };
    };
    let file: ResultFileFacts | null = null;
    if (s.type === "image" || s.type === "pdf") {
        const width = finite(f.dimensions?.originalWidth);
        const height = finite(f.dimensions?.originalHeight);
        const size = finite(f.originalSize);
        file = {
            kind: s.type,
            ...(size != null ? { size } : {}),
            ...(width != null && height != null ? { width, height } : {}),
        };
    }
    return {
        content: texts.join("\n\n"),
        ...(images.length > 0 ? { images } : {}),
        ...(file ? { file } : {}),
    };
}

export class ClaudeTranslator implements OutputTranslator {
    /**
     * `replay`: translating stored history. A replayed user line has no wire
     * timestamp; inventing Date.now() here would win over parseHistoryLines'
     * batch stamp for that line and show every restored user message as sent
     * "just now" (ReAgent P1, #3620). Replay leaves it unset.
     *
     * `inputIncludesCache`: the CLI's `usage.input_tokens` is already the whole
     * prompt, cached tokens included (Qwen Code), not Claude's uncached share.
     */
    constructor(private readonly opts: { replay?: boolean; inputIncludesCache?: boolean } = {}) {}

    private currentToolCallId: string | null = null;
    private currentToolName: string | null = null;
    private toolInputBuffer: string = "";
    // Map tool_use_id → tool name so tool_result can resolve the name
    // (Anthropic API does not include tool_name on tool_result blocks)
    private toolNameById: Map<string, string> = new Map();
    /**
     * The id of the message whose fragments are streaming now, and the ids whose text, and whose thinking, arrived as
     * fragments. A reply read from the transcript (a replay, or a pane that fills from the transcript poll) has its
     * finished text only as the complete `assistant` lines, so a message with no fragments is drawn from those lines.
     */
    private streamingMessageId: string | null = null;
    private readonly streamedText: Set<string> = new Set();
    private readonly streamedThinking: Set<string> = new Set();
    /** Text, or thinking, fragments arrived since the last complete line that ended a message's text or tool call. */
    private textPending = false;
    private thinkingPending = false;
    /** The words drawn from fragments since the message started, or since its last complete line of that kind. */
    private textFragments: string[] = [];
    private thinkingFragments: string[] = [];
    /**
     * The message the next fragments are of. Null once that message's text or tool call was read whole, or it stopped:
     * the next message's start may have been lost, so the last id seen proves nothing.
     */
    private openMessageId: string | null = null;
    /** The message the fragments drawn are of, where that is known. */
    private textOwner: string | null = null;
    private thinkingOwner: string | null = null;
    private readonly drawnWords = new DrawnWords();

    translate(rawEvent: any): StreamEvent[] {
        if (!rawEvent || typeof rawEvent !== "object") return [];
        this.noteTurnBoundary(rawEvent);
        // Case 1: Already a StreamEvent (text/thinking/tool_call/...). Never a message's row: that is from its record.
        if (this.isStreamEvent(rawEvent)) {
            return [rawEvent as StreamEvent];
        }

        // Case 2: Wrapped in {"type":"stream_event","event":{...}}
        if (rawEvent.type === "stream_event" && rawEvent.event) {
            return this.translateInnerEvent(rawEvent.event);
        }

        // Case 3: Top-level "assistant" event (complete message)
        if (rawEvent.type === "assistant" && rawEvent.message) {
            // Skip partial snapshots — the same text arrives incrementally
            // via stream_event → content_block_delta before each snapshot,
            // so processing it here would produce duplicate document nodes.
            if (rawEvent.partial === true) return [];
            return this.handleAssistantMessage(
                rawEvent.message,
                rawEvent.parent_tool_use_id == null,
                rawEvent.isApiErrorMessage === true || rawEvent.error != null,
            );
        }

        // Case 4: Top-level "user" event (tool results). Pass the full
        // event so `tool_use_result` (sibling of `message`) is reachable.
        if (rawEvent.type === "user" && rawEvent.message) {
            return this.handleUserMessage(rawEvent.message, rawEvent.tool_use_result, deviceOrigin(rawEvent), originFields(rawEvent, true));
        }

        // Case 5: rate_limit_event — CLI is waiting on a 429, will retry.
        // Claude Code also sends it as a usage report on ordinary requests,
        // with `rate_limit_info.status` "allowed" or "allowed_warning" (seen on
        // 2.1.288: every one of a session's 46 was "allowed"). Only "rejected"
        // means it is held back; the rest showed a false "Rate limited".
        if (rawEvent.type === "rate_limit_event") {
            const status = rawEvent.rate_limit_info?.status;
            if (status != null && status !== "rejected") return [];
            return [{
                type: "provider_waiting",
                reason: "rate_limited" as const,
                retryAfterMs: typeof rawEvent.retry_after_ms === "number"
                    ? rawEvent.retry_after_ms
                    : null,
            }];
        }

        // Case 5a: Top-level "result" event — session complete with stats
        if (rawEvent.type === "result") {
            return this.handleResultEvent(rawEvent);
        }

        // Case 5: Raw Anthropic API event (content_block_delta, etc.)
        if (this.isAnthropicEvent(rawEvent)) {
            return this.translateInnerEvent(rawEvent);
        }

        // Unknown format - discard
        return [];
    }

    private handleResultEvent(rawEvent: any): StreamEvent[] {
        const events: StreamEvent[] = [];
        // Surface errors as an inline transcript node so the user sees the
        // failure reason in context. Covers both HTTP API errors (401/429/…
        // with api_error_status) and CLI-level/network errors (is_error:true
        // but no numeric api_error_status). Spec: SPEC_AGENT_ERROR_FRAMEWORK §P1.3
        let failed = false;
        if (rawEvent.is_error === true) {
            const code = typeof rawEvent.api_error_status === "number"
                ? rawEvent.api_error_status
                : 0; // 0 = non-HTTP error (network / CLI crash)
            // Field priority: result → error.message → error (string)
            // → generic fallback. NOTE this deliberately differs from
            // the backend classifier's frame_error_text
            // (agents/failure.rs), which checks error.message FIRST —
            // real Claude-CLI error frames put their primary text in
            // `result`, and keeping it first preserves that existing
            // behavior; the new fields only fill the gap when `result`
            // is absent. That gap: AgentMux's own synthesized frames
            // (e.g. the identity spawn gate's error_during_execution
            // refusal, agent_io.rs/input.rs) carry their detail in
            // `error.message` with no `result` at all — reading only
            // `result` rendered every gate refusal as a bare "Agent
            // encountered an error" with the actionable "bind an
            // account in Connectors" text silently dropped (live
            // repro: claudius v0.54.14 Agent1, 2026-08-09). The CLI's own
            // failures before a turn ("No conversation found with session
            // ID: …") come only in `errors`.
            const firstError = Array.isArray(rawEvent.errors) ? rawEvent.errors.find((e: unknown) => typeof e === "string" && e) : undefined;
            const message = typeof rawEvent.result === "string"
                ? rawEvent.result
                : typeof rawEvent.error?.message === "string"
                    ? rawEvent.error.message
                    : typeof rawEvent.error === "string"
                        ? rawEvent.error
                        : firstError ?? (code > 0 ? `API error ${code}` : "Agent encountered an error");
            // A `--resume` the CLI can't find (the session was recorded under another account or
            // config dir) is not a failure of the turn: srv clears the id and starts the agent
            // fresh with its record, and the pane's resume notice says so. No error row.
            const unresumable = typeof rawEvent.result !== "string" && /^No conversation found with session ID/.test(message);
            if (!unresumable) {
                // Turns AgentMux interrupted on purpose (loop guard, spend cap, Supervisor cancel, pane close)
                // carry `agentmux_stopped: true`: show their reason, but do not mark the turn failed.
                if (rawEvent.agentmux_stopped !== true) {
                    failed = true;
                }
                events.push({ type: "error_result", code, message });
            }
        }
        const stats: SessionStats = {};
        if (typeof rawEvent.cost_usd === "number") stats.cost_usd = rawEvent.cost_usd;
        if (typeof rawEvent.duration_ms === "number") stats.duration_ms = rawEvent.duration_ms;
        if (typeof rawEvent.num_turns === "number") stats.num_turns = rawEvent.num_turns;
        // input_tokens is only the uncached prompt; cache_creation/cache_read
        // carry the rest of the real prompt size. Preserve the split (not
        // just the sum) — see SessionStats' fresh_input_tokens doc comment.
        const usage = rawEvent.usage;
        if (usage && typeof usage === "object") {
            const cacheCreation = usage.cache_creation_input_tokens ?? 0;
            const cacheRead = usage.cache_read_input_tokens ?? 0;
            // Claude: input_tokens is the uncached share. A CLI whose
            // input_tokens already counts the cache would be summed twice.
            const input = this.opts.inputIncludesCache
                ? (usage.input_tokens ?? 0)
                : (usage.input_tokens ?? 0) + cacheCreation + cacheRead;
            const freshInput = this.opts.inputIncludesCache
                ? Math.max(0, input - cacheCreation - cacheRead)
                : (usage.input_tokens ?? 0);
            const output = usage.output_tokens ?? 0;
            if (input > 0) {
                stats.input_tokens = input;
                stats.fresh_input_tokens = freshInput;
                stats.cache_creation_input_tokens = cacheCreation;
                stats.cache_read_input_tokens = cacheRead;
            }
            if (output > 0) stats.output_tokens = output;
        }
        events.push({ type: "session_end", stats, ...(failed ? { failed: true } : {}) });
        return events;
    }

    reset(): void {
        this.streamingMessageId = null;
        this.openMessageId = null;
        this.streamedText.clear();
        this.streamedThinking.clear();
        this.textPending = false;
        this.thinkingPending = false;
        this.forgetFragments();
        this.currentToolCallId = null;
        this.currentToolName = null;
        this.toolInputBuffer = "";
        this.toolNameById.clear();
        this.drawnWords.clear();
    }

    /**
     * Stub. Claude Code CLI does not currently emit a structured
     * `permission_request` stream event; in non-bypass + non-interactive
     * mode it prompts y/n on the controlling tty. Detection strategy
     * (line-pattern recognition vs. waiting for an upstream event) is
     * decided in a later v1 PR — see
     * docs/specs/SPEC_DECISION_PROMPT_2026_04_24.md §9.1. This hook is
     * here so the rest of the system can wire to the right interface
     * shape today.
     */
    parsePermissionRequest(_raw: unknown): PermissionRequestEvent | null {
        return null;
    }

    /** A turn boundary: fragments of an interrupted reply kept from an earlier turn must not hide the next reply. */
    private noteTurnBoundary(rawEvent: any): void {
        if (rawEvent.type === "result" || (rawEvent.type === "user" && typeof rawEvent.message?.content === "string")) {
            this.textPending = false;
            this.thinkingPending = false;
            this.streamingMessageId = null;
            this.openMessageId = null;
            this.forgetFragments();
        }
    }

    private forgetFragments(): void {
        this.textFragments = [];
        this.thinkingFragments = [];
    }

    /**
     * Whether the fragments drawn are short of a complete block's words: the pane joined the reply part way (a window
     * reloaded mid-reply; the transcript it loads has none of the reply in progress), or lost some of them. Only a line
     * with one block of the kind can say which words the fragments were, and only when they are its words: after lines
     * were lost, an older reply's line can follow a newer reply's fragments. The caller rules out a line of another id.
     */
    private isShort(content: any[], kind: "text" | "thinking", whole: unknown, drawn: string[]): whole is string {
        return drawn.length > 0 && typeof whole === "string" && whole.length > drawn.join("").length
            && content.filter((b) => b?.type === kind).length === 1 && holdsInOrder(whole, drawn);
    }

    /**
     * A reply's words from its complete line, as far as the fragments haven't drawn them. A line older than the
     * fragments drawn takes their place in the open row, and they follow it in a row of their own.
     */
    private drawBlock(
        content: any[],
        block: any,
        line: { id: string | null; streamed: boolean; older: boolean; ownRow: boolean },
    ): StreamEvent[] {
        const kind: "text" | "thinking" = block.type;
        const whole: unknown = block[kind];
        const drawn = kind === "text" ? this.textFragments : this.thinkingFragments;
        if (!this.isOfAnotherMessage(kind, line.id) && this.isShort(content, kind, whole, drawn)) {
            this.drawnWords.drawn(line.id, kind, whole, true);
            return [{ type: kind, content: whole, replaces: drawn.join("") }];
        }
        const makesWay = line.older && drawn.length > 0;
        if (line.streamed && !makesWay) return [];
        if (typeof whole !== "string") {
            console.warn(`[claude-translator] a reply's ${kind} block has no text and was not drawn`, line.id);
            return [];
        }
        if (whole.length === 0) return [];
        if (!makesWay) {
            if (!line.older) this.drawnWords.drawn(line.id, kind, whole);
            return [{ type: kind, content: whole, ...(line.ownRow ? { ownRow: true } : {}) }];
        }
        const newer = drawn.join("");
        // Drawn already from its own fragments: only the part of them the open row still holds is to be put right.
        const seen = line.id !== null && (kind === "text" ? this.streamedText : this.streamedThinking).has(line.id);
        return [
            { type: kind, content: whole, before: newer, ...(seen ? { drawnAlready: true } : {}) },
            { type: kind, content: newer, after: true },
        ];
    }

    /**
     * Whether a complete line is of an older message than the fragments drawn: another id than theirs, or, where theirs
     * is not known, another than the last one seen and blocks of the kind that do not hold them. After lines are lost such
     * a line is read after newer fragments, which then wait for their own. Replies often start with the same words, so
     * a known id decides before the words do.
     */
    private isOlderThanFragments(content: any[], kind: "text" | "thinking", id: string | null): boolean {
        const drawn = kind === "text" ? this.textFragments : this.thinkingFragments;
        if (drawn.length === 0) return false;
        return this.isOfAnotherMessage(kind, id) || (id !== this.streamingMessageId
            && !holdsInOrder(content.filter((b) => b?.type === kind).map((b) => b[kind]).join(""), drawn));
    }

    private isOfAnotherMessage(kind: "text" | "thinking", id: string | null): boolean {
        const owner = kind === "text" ? this.textOwner : this.thinkingOwner;
        return owner !== null && id !== null && id !== owner;
    }

    private isStreamEvent(event: any): boolean {
        const streamTypes = [
            "text",
            "thinking",
            "tool_call",
            "tool_result",
            "session_end",
            "provider_waiting",
        ];
        return streamTypes.includes(event.type);
    }

    private isAnthropicEvent(event: any): boolean {
        const anthropicTypes = [
            "message_start",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "message_delta",
            "message_stop",
        ];
        return anthropicTypes.includes(event.type);
    }

    private translateInnerEvent(event: any): StreamEvent[] {
        switch (event.type) {
            case "message_start":
                return this.handleMessageStart(event);

            case "content_block_start":
                return this.handleContentBlockStart(event);

            case "content_block_delta":
                return this.handleContentBlockDelta(event);

            case "content_block_stop":
                return this.handleContentBlockStop(event);

            case "message_stop":
                this.openMessageId = null;
                return [];

            case "message_delta":
            case "ping":
                // Metadata events - discard
                return [];

            default:
                return [];
        }
    }

    /**
     * Top-level "assistant" event contains the complete message.
     *
     * Text and thinking are drawn here when no fragments of that kind arrived for the message: a live feed that
     * streams them has already drawn them (drawing again would duplicate the nodes), but a pane that fills from the
     * transcript poll, and a replay, never get fragments, and the complete line is the only place the reply is.
     * Where the fragments drawn are only part of a block (`isShort`), the whole of it takes their place.
     *
     * Tool_use blocks are always extracted: they carry the final parsed params that content_block_start +
     * content_block_stop may not have fully resolved yet. Node-ID deduplication in useAgentStream handles the case
     * where the tool node was already added via streaming.
     */
    private handleAssistantMessage(message: any, mainThread = true, apiError = false): StreamEvent[] {
        if (!message || !Array.isArray(message.content)) return [];

        const events: StreamEvent[] = [];
        let hasToolUse = false;
        let hasText = false;
        const id = typeof message.id === "string" ? message.id : null;
        // A line the CLI makes itself (an API error) is no part of a reply that broke off before it: that one stays
        // as it is, and neither this line nor the next reply is held back for its fragments.
        const synthetic = mainThread && (apiError || message.model === "<synthetic>");
        const ownRow = synthetic && (this.textFragments.length > 0 || this.thinkingFragments.length > 0);
        if (synthetic) {
            this.textPending = false;
            this.thinkingPending = false;
            this.forgetFragments();
        }
        const older = mainThread
            && (this.isOlderThanFragments(message.content, "text", id) || this.isOlderThanFragments(message.content, "thinking", id));
        const textStreamed = this.textPending || (id !== null && this.streamedText.has(id));
        const thinkingStreamed = this.thinkingPending || (id !== null && this.streamedThinking.has(id));
        for (const block of message.content) {
            if (mainThread && (block.type === "text" || block.type === "thinking")) {
                const streamed = block.type === "text" ? textStreamed : thinkingStreamed;
                events.push(...this.drawBlock(message.content, block, { id, streamed, older, ownRow }));
            }
            if (block.type === "tool_use") {
                hasToolUse = true;
                this.currentToolCallId = block.id;
                this.currentToolName = block.name;
                if (block.id && block.name) {
                    this.toolNameById.set(block.id, block.name);
                }
                events.push({
                    type: "tool_call",
                    tool: block.name,
                    id: block.id,
                    params: typeof block.input === "object" && block.input !== null
                        ? block.input
                        : {},
                });
            }
            if (block.type === "text" && typeof block.text === "string" && block.text.trim().length > 0) {
                hasText = true;
            }
        }
        if (mainThread && id === this.openMessageId && (hasText || hasToolUse)) this.openMessageId = null;
        if (mainThread && !older) {
            if (message.content.some((b: any) => b?.type === "text")) this.textFragments = [];
            if (message.content.some((b: any) => b?.type === "thinking")) this.thinkingFragments = [];
        }
        if ((hasToolUse || hasText) && !older) {
            this.textPending = false;
            this.thinkingPending = false;
        }
        // In persistent/interactive mode the process never exits between turns,
        // so "result" is only emitted at session teardown. Detect per-turn
        // completion here instead. A message only counts as the real final
        // response of a turn once it contains actual explanation text — not
        // merely "no tool_use". A thinking-only or empty message is a
        // transitional state (e.g. the model is still assembling its
        // response, or a message boundary landed between a tool result and
        // the model's real reply); firing session_end there settles the UI
        // to "Worked" a beat before the real explanation streams in, then
        // immediately reopens it — see
        // SPEC_PERSISTENT_TURN_END_TEXT_GATE_2026_07_30.md. In subprocess
        // (--print) mode the "result" event fires a duplicate TurnEnd, which
        // is a no-op (first-done-wins in the reducer).
        //
        // stop_reason check (2026-08-08 recurrence of the same symptom the
        // text gate was built for): the CLI splits each API message into ONE
        // assistant frame PER content block — a real session showed zero
        // combined [text, tool_use] frames across 1,790 assistant frames.
        // Narration text preceding a tool call therefore arrives as its own
        // text-only frame (hasText, no tool_use) and passed the gate, ending
        // the turn mid-work — 377 of 409 text-only frames in that session
        // were this mid-turn kind, all stamped stop_reason "tool_use", while
        // genuine finals carry "end_turn"/"stop_sequence". Only suppress on
        // an AFFIRMATIVE "tool_use" — null/undefined (an older CLI that
        // doesn't stamp it) and every terminal reason still end the turn, so
        // this cannot reintroduce #1757's stuck-forever failure; the 180s
        // liveness watchdog remains the backstop either way.
        if (!hasToolUse && hasText && message.stop_reason !== "tool_use" && !apiError) {
            events.push({ type: "session_end", stats: {} });
        }
        return events;
    }

    /**
     * Top-level "user" event contains tool_result blocks. The caller
     * forwards `event.tool_use_result` here so the structured shape
     * (`stdout/stderr/interrupted`) reaches `buildToolResults` —
     * keeps this path symmetric with the `message_start` user-role
     * path.
     */
    private handleUserMessage(
        message: any,
        structuredResult?: any,
        fromDevice?: string,
        origin: ReturnType<typeof originFields> = {}
    ): StreamEvent[] {
        const content = message.content;
        if (!content) return [];

        // Handle string content
        if (typeof content === "string") {
            return [
                {
                    type: "user_message",
                    message: content,
                    timestamp: this.opts.replay ? undefined : Date.now(),
                    ...(fromDevice ? { fromDevice } : {}),
                    ...origin,
                },
            ];
        }

        // Handle array content with tool_result blocks
        if (Array.isArray(content)) {
            // A user message sent with images: image blocks, then its text.
            // The text carries the <attached_images> list, which the stream
            // parser turns back into thumbnails; the base64 itself is not
            // rendered. SPEC_AGENT_PANE_IMAGE_ATTACHMENTS_2026_09_26.md §6.7.
            // Only when an image block is present: text-only arrays are also
            // how Claude Code records "[Request interrupted by user]" and
            // other meta lines, which were never rendered as user messages.
            const hasToolResult = content.some((b: any) => b?.type === "tool_result");
            const hasImage = content.some((b: any) => b?.type === "image");
            if (!hasToolResult && hasImage) {
                const text = content
                    .filter((b: any) => b?.type === "text" && typeof b.text === "string")
                    .map((b: any) => b.text as string)
                    .join("\n\n");
                if (text) {
                    return [{ type: "user_message", message: text, timestamp: this.opts.replay ? undefined : Date.now(), ...origin }];
                }
                return [];
            }
            const results = this.buildToolResults(content, structuredResult);
            return results;
        }

        return [];
    }

    /**
     * message_start may contain tool_result blocks when role is "user"
     * (these are the results of tool calls being fed back to Claude).
     *
     * Claude Code emits TWO views of the result:
     *   - `message.content[N].content` — human-readable string the model
     *     sees (concatenated stdout/stderr/exit prefix).
     *   - `event.tool_use_result` — sibling structured object with
     *     `stdout`, `stderr`, and optional `interrupted`.
     *
     * The structured shape is what BashOutputViewer (and other
     * per-tool viewers) expect — `result.stdout` / `result.stderr`.
     * Prefer it; fall back to the string-wrapped form when the
     * provider didn't emit a structured shape (e.g. non-bash tools,
     * older Claude Code).
     */
    private handleMessageStart(event: any): StreamEvent[] {
        const message = event.message;
        if (!message) return [];
        if (message.role === "assistant") {
            this.forgetFragments();
            this.openMessageId = typeof message.id === "string" ? message.id : null;
            this.drawnWords.messageStarted(this.openMessageId);
        }
        if (message.role === "assistant" && typeof message.id === "string") this.streamingMessageId = message.id;

        // Check for tool_result blocks in user messages
        if (message.role === "user" && Array.isArray(message.content)) {
            return this.buildToolResults(message.content, event.tool_use_result);
        }

        return [];
    }

    /**
     * Shared tool_result builder used by both entry points
     * (`message_start` with role:user, and top-level `user` events).
     *
     * `tool_use_result` is a sibling of `message` on the event — it
     * carries structured `{ stdout, stderr, interrupted }` for the
     * tool that just ran. With a SINGLE tool_result block in the
     * message we can confidently apply it; with multiple blocks
     * (parallel tool use) the structured result is unattributable
     * (Claude doesn't include a `tool_use_id` inside it), so every
     * block falls back to the per-block string form.
     *
     * Note: Claude's `tool_use_result` carries no `exitCode` — only
     * stdout/stderr/interrupted. The wrapper encodes the exit code
     * as an `<exited N in Ts>` prefix in stdout; BashOutputViewer
     * parses it back out at render time so failed bash commands stay
     * visible even when stderr is empty.
     */
    private buildToolResults(content: any[], structuredResult: any): StreamEvent[] {
        const results: StreamEvent[] = [];
        const toolResultBlocks = content.filter(
            (b: any) => b && b.type === "tool_result",
        );
        // Only apply the terminal-style sibling (stdout/stderr/interrupted) when it
        // is actually terminal-shaped. Web search and other non-bash tools may carry
        // a structuredResult sibling in a different shape; applying it would discard
        // the real block.content (e.g. the web_search_result string/array).
        const isTerminalShaped = (r: unknown): boolean =>
            Boolean(r && typeof r === "object" && !Array.isArray(r)
                && ("stdout" in (r as object) || "stderr" in (r as object) || "interrupted" in (r as object)));
        const canApplyStructured =
            toolResultBlocks.length === 1
            && isTerminalShaped(structuredResult);
        for (const block of content) {
            if (block.type === "tool_result") {
                const isError = block.is_error === true;
                const toolId = block.tool_use_id || `tool_${Date.now()}`;
                // Only apply the structured sibling result when block.content is a string
                // (the bash stdout path). If block.content is already an array/object
                // (e.g. web_search_result blocks), use it directly — applying the
                // terminal-shaped { stdout, stderr } sibling would discard the real data.
                const blockContentIsString = typeof block.content === "string";
                // An all-text content-block array (MCP tools, Agent reports)
                // is text: join it into the same `{content}` shape a string
                // result gets. Raw, it rendered as a `type | text` table or
                // `0: {2 keys}`. Arrays with any other block (image,
                // tool_reference) pass through for their own renderers.
                // SPEC_TOOL_PREVIEW_CONTENT_FIRST_2026_09_26.md §3.6.
                const blockText = textOfContentBlocks(block.content);
                // Images and documents (a Read of an image or PDF, a
                // screenshot): the text, the images, and the file's facts.
                const media =
                    blockText == null
                        ? mediaResultOf(block.content, toolResultBlocks.length === 1 ? structuredResult : null)
                        : null;
                const fallback = blockContentIsString
                    ? { content: block.content }
                    : blockText != null
                      ? { content: blockText }
                      : (media ?? block.content);
                const useStructured = canApplyStructured && blockContentIsString;
                // A file tool's structured result says which lines it touched: a
                // Read's `startLine` / `numLines` / `totalLines` (and whether the
                // token cap cut it short), an Edit's or Write's patch hunks. Keep
                // those numbers (never the file text, base64 or old file beside
                // them) so the row can show the range (agent-model/file-range.ts).
                const extras =
                    !useStructured && toolResultBlocks.length === 1 && blockContentIsString
                        ? fileResultExtras(structuredResult)
                        : null;
                results.push({
                    type: "tool_result",
                    tool: block.tool_name || this.toolNameById.get(toolId) || "Unknown",
                    id: toolId,
                    status: isError ? "failed" : "success",
                    result: useStructured
                        ? structuredResult
                        : extras
                          ? { content: block.content, ...extras }
                          : fallback,
                });
            }
        }
        return results;
    }

    /**
     * content_block_start begins a new content block.
     * For tool_use blocks, emit a tool_call event.
     */
    private handleContentBlockStart(event: any): StreamEvent[] {
        const block = event.content_block;
        if (!block) return [];

        if (block.type === "tool_use") {
            this.currentToolCallId = block.id || `tool_${Date.now()}`;
            this.currentToolName = block.name || "Unknown";
            this.toolInputBuffer = "";
            // Record id→name so tool_result can resolve the tool name
            if (this.currentToolCallId && this.currentToolName) {
                this.toolNameById.set(this.currentToolCallId, this.currentToolName);
            }

            return [
                {
                    type: "tool_call",
                    tool: this.currentToolName!,
                    id: this.currentToolCallId!,
                    params: {},
                },
            ];
        }

        // text or thinking blocks start empty - wait for deltas
        return [];
    }

    /**
     * content_block_delta provides incremental content.
     */
    private handleContentBlockDelta(event: any): StreamEvent[] {
        const delta = event.delta;
        if (!delta) return [];
        const piece: unknown = delta.type === "text_delta" ? delta.text : delta.type === "thinking_delta" ? delta.thinking : null;
        // Drawn already from the complete line, which was read before this arrived.
        const kind = delta.type === "text_delta" ? "text" : "thinking";
        const index: number | null = typeof event.index === "number" ? event.index : null;
        if (typeof piece === "string" && piece && this.drawnWords.repeats(kind, piece, index)) return [];

        if (delta.type === "text_delta") {
            this.textPending = true;
            if (this.streamingMessageId) this.streamedText.add(this.streamingMessageId);
        } else if (delta.type === "thinking_delta") {
            this.thinkingPending = true;
            if (this.streamingMessageId) this.streamedThinking.add(this.streamingMessageId);
        }
        switch (delta.type) {
            case "text_delta":
                if (delta.text) {
                    // Fragments of two messages, left by a lost start, have no one owner.
                    this.textOwner = this.textFragments.length === 0 || this.textOwner === this.openMessageId ? this.openMessageId : null;
                    this.textFragments.push(delta.text);
                    return [{ type: "text", content: delta.text }];
                }
                break;

            case "thinking_delta":
                if (delta.thinking) {
                    this.thinkingOwner = this.thinkingFragments.length === 0 || this.thinkingOwner === this.openMessageId ? this.openMessageId : null;
                    this.thinkingFragments.push(delta.thinking);
                    return [{ type: "thinking", content: delta.thinking }];
                }
                break;

            case "input_json_delta":
                // Accumulate tool input JSON incrementally
                if (delta.partial_json) {
                    this.toolInputBuffer += delta.partial_json;
                }
                break;
        }

        return [];
    }

    /**
     * content_block_stop ends a content block.
     * For tool_use blocks, parse the accumulated input and update the tool_call.
     */
    private handleContentBlockStop(_event: any): StreamEvent[] {
        if (this.currentToolCallId && this.toolInputBuffer) {
            try {
                const params = JSON.parse(this.toolInputBuffer);
                // Emit an updated tool_call with parsed params
                const result: StreamEvent[] = [
                    {
                        type: "tool_call",
                        tool: this.currentToolName || "Unknown",
                        id: this.currentToolCallId,
                        params,
                    },
                ];
                this.currentToolCallId = null;
                this.currentToolName = null;
                this.toolInputBuffer = "";
                return result;
            } catch {
                // Failed to parse accumulated JSON - ignore
            }
        }

        this.currentToolCallId = null;
        this.currentToolName = null;
        this.toolInputBuffer = "";
        return [];
    }
}
