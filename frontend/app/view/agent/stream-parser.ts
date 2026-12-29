// Copyright 2024, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * NDJSON Stream Parser for Claude Code output
 *
 * Parses NDJSON stream from Claude Code (--output-format stream-json)
 * and converts events into DocumentNode objects for rendering.
 */

import {
    AgentErrorNode,
    AgentMessageEvent,
    AGENT_MESSAGE_ICONS,
    DIRECTION_ICONS,
    DocumentNode,
    ErrorResultEvent,
    JektDeliveryTier,
    JektMessageNode,
    JektTier,
    JektTrust,
    MemoryReinjectionNode,
    StreamEvent,
    TextEvent,
    ThinkingEvent,
    ToolCallEvent,
    ToolChunkEvent,
    ToolLogChunk,
    ToolNode,
    ToolResultEvent,
    ToolResultSource,
    UserMessageEvent,
} from "../../agent-model/types";
import type { WriterTag } from "../../agent-model/node-types";
import { buildMemoryReinjectionNodeFromReplay, isCatchUpMessage } from "./memory-reinjection";
import { splitAttachedImages } from "./attachments/attached-images";
import { parseCliTurn } from "../../agent-model/cli-wrappers";
import { splitSystemNotes } from "./system-notes";
import { toolDetailOf, toolIcon } from "../../agent-model/tool-descriptors";
import { agentRouteName } from "./agent-slug";
import { notChecked } from "./components/jekt-trust-wording";
import { parseSupervisorHeader } from "@/app/store/supervisor";
import type { MessageOrigin } from "@/types/rpc/MessageOrigin";
import { t } from "@/app/i18n/i18n";

/**
 * Detects the auto-generated startup payload by its literal first
 * heading. `buildStartupPayload` emits `# Session Context` on the
 * first line — this regex pins that contract. Updating the heading
 * there without updating this regex will break the startup
 * collapse-on-hover render. The L1 test on
 * `ClaudeCodeStreamParser.userMessageToNode` asserts both
 * positive and negative cases.
 *
 * Spec:
 * `docs/specs/SPEC_USER_INPUT_VISIBILITY_AND_STARTUP_COLLAPSE_2026_05_24.md`.
 */
export const STARTUP_HEADING_RE = /^# Session Context\b/;

/**
 * Matches a full `[JEKT:...]...[/JEKT]` marker block spanning the whole
 * message. Produced by `wrap_jekt_message` (`crates/srv-core/src/backend/
 * reactive/sanitize.rs`) and the cloud relay's own wrapper — the two current producers of this format. Group 1 is the
 * structured tag's field string (`FROM=... TO=... TIER=...`); group 2 is
 * everything between the tag line and the closing `[/JEKT]`.
 *
 * Spec: docs/specs/SPEC_JEKT_SECURITY_AND_VISIBILITY_2026_07_01.md §3.1.
 */
const JEKT_BLOCK_RE = /^\[JEKT:([^\]\n]+)\]\r?\n([\s\S]*?)\r?\n\[\/JEKT\]\s*$/;

/**
 * A Swarm broadcast turn: one `[BROADCAST:FROM=user VIA=swarm TO=... RECIPIENTS=n
 * MSGID=... TS=...]` header line, then the body. Produced by
 * `broadcast_turn_message` (`crates/srv-core/src/backend/reactive/sanitize.rs`). Group 1
 * is the field string; group 2 is the body.
 *
 * Spec: docs/specs/SPEC_SWARM_BROADCAST_AS_USER_MESSAGE_2026_10_01.md §4.5.
 */
const BROADCAST_HEADER_RE = /^\[BROADCAST:([^\]\n]+)\]\r?\n([\s\S]*)$/;

/**
 * Splits a broadcast header off a user message. Only the exact shape srv writes
 * counts (`FROM=user VIA=swarm`, or `VIA=fleet`, the pane's coming name); anything else falls through
 * to plain text, so a malformed or lookalike header is shown as written rather than dressed up.
 */
function parseBroadcastHeader(
    message: string,
): { body: string; recipients?: number; msgId?: string } | null {
    const match = BROADCAST_HEADER_RE.exec(message.trim());
    if (!match) return null;
    const fields = parseJektTagFields(match[1]);
    if (fields.FROM !== "user" || (fields.VIA !== "swarm" && fields.VIA !== "fleet")) return null;
    const recipients = Number.parseInt(fields.RECIPIENTS ?? "", 10);
    return {
        body: match[2],
        ...(Number.isFinite(recipients) && recipients > 0 ? { recipients } : {}),
        ...(fields.MSGID ? { msgId: fields.MSGID } : {}),
    };
}

/**
 * The mark srv puts in front of what the person typed, for the model: `[USER:FROM=user TS=<secs>]` on its own line
 * (or `[USER:FROM=user VIA=chat CHAT=<conversation> TS=<secs>]` for their message from a Chat pane; older records have no `CHAT=`)
 * (`user_turn_message`, `crates/srv-core/src/backend/reactive/sanitize.rs`). The record stores the words without it;
 * this drops it from a record that kept it, so the pane shows what was typed. Only the exact shape counts.
 */
const USER_MARK_RE = /^\[USER:FROM=user (?:VIA=chat (?:CHAT=[^\s=[\]]+ )?)?TS=\d+\]\r?\n/;

function stripUserMark(message: string): string {
    return message.replace(USER_MARK_RE, "");
}

const VALID_JEKT_TIERS: ReadonlySet<string> = new Set(["info", "coord", "sensitive"]);
const VALID_JEKT_DELIVERY_TIERS: ReadonlySet<string> = new Set(["host", "channel", "lan", "wan"]);
const VALID_JEKT_TRUST: ReadonlySet<string> = new Set([
    "host-verified",
    "channel-verified",
    "lan-verified",
    "person-verified",
    "wan-verified",
    "service-verified",
    "self-declared",
    "unverified",
    "network-claimed",
]);

/**
 * The sender srv-core's marker names for a message from a local program with no token (`UNPROVEN_FROM` in
 * `crates/srv-core/src/backend/reactive/sanitize.rs`, tmux support spec §7.2). The `?` is what keeps it from
 * reading as an agent id; a pane shows it in words instead ([`jektSenderLabel`]).
 */
const UNPROVEN_SENDER = "?local-program";

/** A jekt's sender as a person reads it: an unproven one says what sent it, not a name no agent carries. */
export function jektSenderLabel(from: string): string {
    return from === UNPROVEN_SENDER ? t("streamParser.unprovenSender") : from;
}

/**
 * A held jekt (SPEC_DURABLE_JEKT_DELIVERY_2026_09_24.md §2.4) carries
 * `HELD_FOR=<secs>` and its original send time in `TS`: show that, not the
 * replay time, so a late message never reads as current.
 *
 * `deliveredAt` is the frame's own time, or the receive time for a live frame; a replayed frame has neither
 * (`undefined`), and then the marker's `TS` (its send time, which every jekt carries) is the time. With no `TS`
 * either the result has no timestamp, and the caller's batch stamp fills it: never the time of the replay.
 */
export function heldTiming(
    fields: Record<string, string>,
    deliveredAt: number | undefined,
): { timestamp?: number; heldForSecs?: number } {
    const held = Number.parseInt(fields.HELD_FOR ?? "", 10);
    const sentSecs = Number.parseInt(fields.TS ?? "", 10);
    const sent = Number.isFinite(sentSecs) && sentSecs > 0;
    if (Number.isFinite(held) && held >= 0 && sent) return { timestamp: sentSecs * 1000, heldForSecs: held };
    if (deliveredAt !== undefined) return { timestamp: deliveredAt };
    return sent ? { timestamp: sentSecs * 1000 } : {};
}

/** Parses the `KEY=value` tokens out of a jekt structured-tag string. */
function parseJektTagFields(tag: string): Record<string, string> {
    const fields: Record<string, string> = {};
    const re = /(\w+)=(\S+)/g;
    let m: RegExpExecArray | null;
    while ((m = re.exec(tag))) {
        fields[m[1]] = m[2];
    }
    return fields;
}

/**
 * Strips the presentational scaffolding both jekt-wrapping implementations
 * add around the actual message (divider lines, the "From: X | To: Y | ..."
 * header line, the sensitive-tier warning, the reply hint), leaving just
 * what the sender actually typed/sent. Best-effort: any line that doesn't
 * match a known scaffolding shape is kept, so an unrecognized wrapper
 * variant degrades to showing extra context rather than losing content.
 */
function stripJektEnvelope(body: string, tier: JektTier): string {
    const lines = body.split("\n");
    let start = 0;
    let end = lines.length;

    // Structural positions guaranteed by wrap_jekt_message/wrapJektMessage:
    // [start] divider, [start+1] "From: X | To: Y | ts=Z" header, and — only
    // for TIER=sensitive — a "⚠ ..." warning line plus a blank line right
    // after it. Only strip at these fixed offsets, never mid-body, so a
    // well-formed message that happens to contain a dash line or its own
    // "From:"/"Reply:" text is never mistaken for scaffolding.
    if (/^─+$/.test(lines[start] ?? "")) start++;
    if (/^From:.*\|.*\|/.test(lines[start] ?? "")) start++;
    if (tier === "sensitive" && /^⚠/.test(lines[start] ?? "")) {
        start++;
        if ((lines[start] ?? "") === "") start++;
    }
    if (/^Reply:/.test(lines[end - 1] ?? "")) end--;
    if (/^─+$/.test(lines[end - 1] ?? "")) end--;

    return lines.slice(start, end).join("\n").trim();
}

/**
 * Shared default skip-callback — returns the same empty `Set`
 * reference each call so the no-op path stays allocation-free.
 */
const EMPTY_SKIP_SET: ReadonlySet<string> = new Set<string>();
const STATIC_EMPTY_SKIP_SET_FN = (): ReadonlySet<string> => EMPTY_SKIP_SET;

/** The open row with `drawn`, the part of a block it ends with, made the `whole` block; null when it doesn't end with it. */
function rowMadeWhole<T extends { content: string }>(row: T | null, drawn: string, whole: string): T | null {
    if (!row?.content.endsWith(drawn)) return null;
    return { ...row, content: row.content.slice(0, row.content.length - drawn.length) + whole };
}

export class ClaudeCodeStreamParser {
    private buffer: string = "";
    private nodeIdCounter: number = 0;
    /**
     * Optional callback returning the set of ids the parser must
     * avoid when generating new ones — typically the document
     * store's current `nodeIdSet`. Called **on-demand at each id
     * generation**, NOT captured at construction time.
     *
     * Why on-demand: resumed-session snapshots are restored
     * **asynchronously** (`useHistoryPagination` dispatches
     * `HistoryLoaded` after an RPC round-trip). Capturing a static
     * set at parser construction leaves the parser with an empty
     * skip-set even though the document IS populated by the time
     * the first live event arrives. Codex P1 #2 on PR #1101
     * caught that race after the static-Set version was pushed.
     *
     * **Counter-based ids stay deterministic across instances** so
     * that `parseHistoryLines` (in `useHistoryPagination`) and the
     * live `useAgentStream` parser produce matching ids for the
     * same NDJSON line — that's the contract the
     * `agent-document-store` reducer's `HistoryLoaded` /
     * `StreamFlush` dedup relies on. The skip-callback is the
     * only deviation: the live parser skips over ids that happen
     * to be in the document at id-generation time.
     * `parseHistoryLines` doesn't supply a callback so its
     * counter sequence is unchanged.
     */
    private skipIdsFn: () => ReadonlySet<string> = STATIC_EMPTY_SKIP_SET_FN;
    private pendingToolCalls: Map<string, ToolCallEvent> = new Map();
    // Original call time, keyed by tool_use id — toolResultToNode() reads
    // this so a completed tool's peek-tooltip time reflects when it was
    // CALLED, not when the result arrived (reagent P1 on PR #2392: without
    // this, toolResultToNode() built a fresh node with no timestamp at all,
    // and useAgentStream.ts's generic backfill stamped Date.now() at
    // *result* time instead).
    private pendingToolTimestamps: Map<string, number> = new Map();
    // The transcript line the record being parsed came from, when the caller
    // knows it: stamped on a tool node built from a tool_result, so an
    // unloaded result can be read back
    // (SPEC_AGENT_PANE_TOOL_RESULT_UNLOADING_2026_10_01.md §3.2).
    private sourceLine: ToolResultSource | null = null;
    private currentAgentId?: string;
    // Mutable node objects for accumulated text/thinking — content is appended in-place
    private currentTextNode: { type: "markdown"; id: string; content: string } | null = null;
    private currentThinkingNode: { type: "markdown"; id: string; content: string; timestamp?: number; metadata: { thinking: true } } | null = null;
    // A jekt that arrives while a text or thinking block is still streaming
    // is held here instead of being emitted, so the block isn't split in two
    // around its bubble: the agent already has the message (srv delivers at
    // once); only its place in the pane waits for the block to end.
    // SPEC_JEKT_IMMEDIATE_DELIVERY_2026_09_28.md §2.2.
    private heldJekts: DocumentNode[] = [];
    // Held jekts whose block has ended, waiting for the caller to take them
    // with drainReleased() and place them BEFORE the node of the event that
    // ended the block.
    private releasedJekts: DocumentNode[] = [];
    // True for the dedicated parser instance parseHistoryLines.ts creates to
    // batch-replay persisted NDJSON at pane-reopen time — false (default) for
    // the live useAgentStream.ts parser. thinking/tool_call events carry no
    // wire-level timestamp of their own (checked directly — neither
    // ThinkingEvent nor ToolCallEvent has one; only a few frame kinds like
    // the real compact_boundary system frame do), so there is no accurate
    // "when did this actually happen" available during replay. Stamping
    // Date.now() anyway would silently show every replayed thinking clump /
    // tool call as "just now" (reagent P2 on PR #2392) — leaving timestamp
    // unset here means the peek tooltip correctly shows no time rather than
    // a confidently wrong one.
    private isReplay: boolean;
    // True from the moment userMessageToNode recognizes a hidden memory-
    // reinjection turn (tryParseMemoryReinjection) until the NEXT real
    // user_message event — every OTHER event type in between (text,
    // thinking, tool_call, tool_result, agent_message, error_result) is
    // suppressed at the top of eventToNode. This is the REPLAY half of
    // SPEC_HIDDEN_MEMORY_REINJECTION_AFTER_COMPACTION_2026_09_22.md §3.2 —
    // the live path's suppression is createHidingStreamFlushQueue, entirely
    // separate; this field exists because parseHistoryLines.ts re-derives
    // nodes from the raw on-disk provider transcript (which DOES contain
    // the hidden turn's own real content and the model's real response to
    // it) independent of whatever the live queue wrapper did in the
    // original session. Defaults false for both live and replay parsers —
    // only ever set true by userMessageToNode itself.
    private hidingUntilNextUserMessage = false;
    // MUST be cleared at every session boundary — reagentx P1, PR #3502,
    // second review round: parseHistoryLines.ts reuses ONE parser instance
    // across an entire concatenated multi-session lines array (it already
    // has precedent for exactly this class of session-boundary reset:
    // lastContext = null on an agentmux_session_outcome "fresh"
    // boundary). Without a matching reset here, a hidden reinjection turn
    // landing as the LAST turn of a session before a process restart/
    // resume leaves the flag above stuck true across the boundary,
    // silently suppressing every event of the NEXT, unrelated session
    // until some future real user_message eventually appears — dropping
    // genuine conversation history, not just failing to hide something.
    // clearHiddenReinjectionState() below is the one sanctioned way to
    // clear it from outside this class: frame-intercepts.ts calls it at
    // every session boundary, for the live stream and replay alike.
    clearHiddenReinjectionState(): void {
        this.hidingUntilNextUserMessage = false;
        this.fallbackCardShown = false;
    }

    // Set by parseHistoryLines.ts on a fallback re-delivery's own card
    // (`agentmux_memory_injected` with `fallback: true`, CD2b): the hidden
    // message right after it is that delivery's echo, already shown as the
    // card, so it adds no row of its own. It is still hidden, as before.
    private fallbackCardShown = false;

    noteFallbackCard(): void {
        this.fallbackCardShown = true;
    }

    /**
     * `skipIds` accepts either a static `ReadonlySet<string>` (for
     * tests and single-pass uses where the document doesn't grow
     * out-of-band) OR a `() => ReadonlySet<string>` callback (for
     * the live `useAgentStream` parser that needs to observe
     * async snapshot restore). The callback form is the
     * production path.
     */
    constructor(opts?: {
        skipIds?: ReadonlySet<string> | (() => ReadonlySet<string>);
        /** See `isReplay`'s own doc comment above. Defaults to `false`
         *  (live-parsing behavior) — `parseHistoryLines.ts` is the only
         *  caller that passes `true`. */
        isReplay?: boolean;
    }) {
        if (opts?.skipIds) {
            this.skipIdsFn = typeof opts.skipIds === "function"
                ? opts.skipIds
                : ((s) => () => s)(opts.skipIds);
        }
        this.isReplay = opts?.isReplay ?? false;
    }

    /**
     * Generate the next node id of the given form (`node_N` /
     * `msg_N` / `user_N`), skipping any value that's already in
     * the document **as of right now** (per `skipIdsFn()`). The
     * skip-loop advances the counter past collisions so
     * subsequent ids don't repeat work. Pure increment when no
     * skip callback is supplied.
     */
    private nextIdOf(prefix: string): string {
        const skip = this.skipIdsFn();
        if (this.idLine != null) {
            // Parsing that knows its transcript line (`setIdLine`): an id of the
            // node's own line in its transcript generation, the same on every
            // load of that line, so it is unique across history pages and
            // stable across reloads. The generation keeps a new transcript's
            // line 0 (after an archive) apart from the old one's.
            const scope = this.idGen ? `${this.idGen.slice(0, 8)}_` : "";
            let id = `${prefix}_${scope}L${this.idLine}_${this.idLineSeq++}`;
            while (skip.has(id)) id = `${prefix}_${scope}L${this.idLine}_${this.idLineSeq++}`;
            return id;
        }
        let id = `${prefix}_${this.nodeIdCounter++}`;
        while (skip.has(id)) {
            id = `${prefix}_${this.nodeIdCounter++}`;
        }
        return id;
    }

    /**
     * Parse a single line of NDJSON.
     *
     * A jekt arriving while a text/thinking block is open returns `null` and is
     * held; callers must take released jekts with `drainReleased()` after every
     * call (and `releaseHeld()` at the end of a turn or input) and place them
     * before the returned node. `parseEvent()` does this itself.
     */
    parseLine(line: string): DocumentNode | null {
        if (!line.trim()) return null;

        try {
            const event = JSON.parse(line) as StreamEvent;
            return this.markedNode(event);
        } catch (err) {
            console.error("Failed to parse NDJSON line:", line, err);
            return null;
        }
    }

    /**
     * Parse a single event object (already parsed from JSON)
     * Returns array of nodes since some events may generate multiple nodes
     */
    async parseEvent(event: any): Promise<DocumentNode[]> {
        const node = this.markedNode(event as StreamEvent);
        // Released jekts first: they arrived before this event.
        const released = this.drainReleased();
        return node ? [...released, node] : released;
    }

    /**
     * Parse a single event synchronously and return the resulting node.
     * Consecutive text/thinking events accumulate into the same node (same id,
     * content grows with each call).
     */
    parseStreamEvent(event: StreamEvent): DocumentNode | null {
        try {
            return this.markedNode(event);
        } catch (err) {
            console.error("Failed to parse stream event:", event.type, err);
            return null;
        }
    }

    /**
     * Return all currently open accumulated nodes (text and/or thinking) and
     * close them so the next text/thinking event starts fresh.
     */
    flushPending(): DocumentNode[] {
        // The block ends here, so anything held for it is released (drain with
        // drainReleased(); the returned nodes below are the block itself).
        this.releaseHeldJekts();
        const nodes: DocumentNode[] = [];
        if (this.currentTextNode) nodes.push(this.currentTextNode);
        if (this.currentThinkingNode) nodes.push(this.currentThinkingNode);
        this.currentTextNode = null;
        this.currentThinkingNode = null;
        return nodes;
    }

    /**
     * Jekts released since the last call — held while a block streamed, now
     * free because it ended. Place them before the node the same parse call
     * returned (they arrived before the event that ended the block).
     */
    drainReleased(): DocumentNode[] {
        const out = this.releasedJekts;
        this.releasedJekts = [];
        return out;
    }

    /** Whether a jekt is being held for a block that is still open. */
    isHolding(): boolean {
        return this.heldJekts.length > 0;
    }

    /** End of turn: release every held jekt (then drainReleased()). */
    releaseHeld(): void {
        this.releaseHeldJekts();
    }

    /**
     * The turn ended: release held jekts and close the open text and thinking
     * runs, so the next turn's text starts a node of its own. Live gets the
     * same from finalizeTurn → flushPending; history replay and other
     * parseLine callers get it here. Without it, replay appended the next
     * turn's text to this one's: replies to two queued messages read
     * "…instruction.Got …" after a reload.
     */
    endTurn(): void {
        this.releaseHeldJekts();
        this.currentTextNode = null;
        this.currentThinkingNode = null;
    }

    private releaseHeldJekts(): void {
        if (this.heldJekts.length === 0) return;
        this.releasedJekts.push(...this.heldJekts);
        this.heldJekts = [];
    }

    private fromContainer = false;

    /** `group` marked as `markedNode` does: a jekt held for an open block is released later, when this record is no longer the one parsed. */
    private markedGroup(group: DocumentNode[]): DocumentNode[] {
        if (this.fromContainer) for (const n of group) (n as WriterTag).fromContainer = true;
        return group;
    }

    /** [`eventToNode`], the row it makes marked when the record being parsed was a container agent's. */
    private markedNode(event: StreamEvent): DocumentNode | null {
        const node = this.eventToNode(event);
        if (this.fromContainer && node) (node as WriterTag).fromContainer = true;
        return node;
    }

    /**
     * Whether the record about to be parsed was written by a container agent (`writtenInContainer`): the nodes it
     * makes are marked `fromContainer`. Callers set it before each record and clear it after, as `setSourceLine`.
     */
    setFromContainer(fromContainer: boolean): void {
        this.fromContainer = fromContainer;
    }

    /**
     * Convert stream event to document node
     */
    private eventToNode(event: StreamEvent): DocumentNode | null {
        // See hidingUntilNextUserMessage's own doc comment. A hidden
        // reinjection's own user_message event is handled below in the
        // normal switch (userMessageToNode decides whether it's a NEW
        // hidden turn, in which case the flag is (re)set, or an ordinary
        // turn that ends this one) — every other event type in between is
        // suppressed outright, matching the live path's queue-level
        // suppression as closely as a stateless-per-line replay parse can.
        if (this.hidingUntilNextUserMessage && event.type !== "user_message") {
            return null;
        }
        switch (event.type) {
            case "text":
                return this.textToNode(event as TextEvent);

            case "thinking":
                return this.thinkingToNode(event as ThinkingEvent);

            case "tool_call":
                this.releaseHeldJekts();
                this.currentTextNode = null;
                this.currentThinkingNode = null;
                return this.toolCallToNode(event as ToolCallEvent);

            case "tool_chunk":
                // tool_chunk does NOT produce a DocumentNode. It routes
                // through the agent-document reducer's ToolChunkAppend
                // command instead — see SPEC_TOOL_BLOCK_LIVE_LOG_2026_05_11.md
                // §3.3. Consumers (useAgentStream) detect this event
                // type ahead of calling the parser and dispatch the
                // command directly, then short-circuit. Returning null
                // here also makes parseLine safe for tool_chunk lines
                // that arrive in history replay.
                return null;

            case "tool_result":
                this.releaseHeldJekts();
                this.currentTextNode = null;
                this.currentThinkingNode = null;
                return this.toolResultToNode(event as ToolResultEvent);

            case "agent_message":
                this.releaseHeldJekts();
                this.currentTextNode = null;
                this.currentThinkingNode = null;
                return this.agentMessageToNode(event as AgentMessageEvent);

            case "user_message": {
                // A catch-up turn's input: AgentMux's, not the user's, and shown
                // as the card srv writes for it rather than as a row. Unlike a
                // reinjection it does not hide what follows: the agent's reply
                // is the point (SPEC_RESUME_PHASE_CATCH_UP_TURN_2026_10_13.md
                // §3.3).
                if (isCatchUpMessage((event as UserMessageEvent).message)) {
                    this.hidingUntilNextUserMessage = false;
                    this.releaseHeldJekts();
                    this.currentTextNode = null;
                    this.currentThinkingNode = null;
                    return null;
                }
                const group = this.markedGroup(this.userMessageToNodes(event as UserMessageEvent));
                // A turn of CLI wrappers with no text has nothing to show.
                if (group.length === 0) return null;
                const node = group[0];
                const echoOfCard = this.fallbackCardShown && node.type === "memory_reinjection";
                this.fallbackCardShown = false;
                if (echoOfCard) {
                    this.releaseHeldJekts();
                    this.currentTextNode = null;
                    this.currentThinkingNode = null;
                    return null;
                }
                // A jekt mid-block waits for the block to end (see heldJekts).
                // Anything else — the human typing — ends the block as before.
                // The same for a note of AgentMux's, which arrives just as unasked.
                if (
                    (node.type === "jekt_message" || node.type === "system_note") &&
                    (this.currentTextNode || this.currentThinkingNode)
                ) {
                    this.heldJekts.push(...group);
                    return null;
                }
                this.releaseHeldJekts();
                this.currentTextNode = null;
                this.currentThinkingNode = null;
                // The rest of the group follows the first, in order: released nodes go before the returned one.
                this.releasedJekts.push(...group.slice(0, -1));
                return group[group.length - 1];
            }

            case "error_result":
                this.releaseHeldJekts();
                this.currentTextNode = null;
                this.currentThinkingNode = null;
                return this.errorResultToNode(event as ErrorResultEvent);

            // Control events that intentionally produce no DocumentNode. The
            // live consumer (useAgentStream) handles these ahead of the parser
            // (`session_end` → finalizeTurn, `provider_waiting` → ProviderWaiting),
            // but history replay re-parses every persisted line through here —
            // returning null silently avoids a warn-spam flood (one per turn).
            case "session_end":
            case "attempt_end":
                // Release held jekts and close open runs (#3977).
                this.endTurn();
                return null;
            case "provider_waiting":
                return null;

            default:
                console.warn("Unknown event type:", (event as any).type);
                return null;
        }
    }

    /** Whether the last `before` event took words out of the open row, so its `after` event has a row to start. */
    private madeWay = false;

    private takeMadeWay(): boolean {
        const made = this.madeWay;
        this.madeWay = false;
        return made;
    }

    /**
     * A row apart from the open one. With `before`: words written before those the open row ends with take their place
     * there, and the newer words start a row of their own with the `after` event. Without an open row that ends with
     * them, or for a line the CLI made (`ownRow`), a row of its own that nothing is appended to.
     */
    private apartRow(event: TextEvent | ThinkingEvent): DocumentNode | null {
        const thinking = event.type === "thinking";
        const open = thinking ? this.currentThinkingNode : this.currentTextNode;
        const newer = event.before;
        if (newer !== undefined && open?.content.endsWith(newer)) {
            const lead = open.content.slice(0, open.content.length - newer.length);
            const ownPart = lead !== "" && event.content.includes(lead);
            // Drawn already, further up: the row is touched only where its lead is part of these words.
            if (event.drawnAlready && !ownPart) return null;
            // A lead that the older words start with is their own fragments: `content` has them whole.
            const content = event.drawnAlready || event.content.startsWith(lead) ? event.content : lead + event.content;
            if (thinking) this.currentThinkingNode = null;
            else this.currentTextNode = null;
            this.madeWay = true;
            return { ...open, content };
        }
        if (event.drawnAlready) return null;
        if (event.ownRow) this.endTurn();
        const row = { type: "markdown" as const, id: this.nextIdOf("node"), content: event.content };
        return thinking ? { ...row, metadata: { thinking: true } } : row;
    }

    /**
     * Convert text event to markdown node.
     * Consecutive text deltas accumulate into the same mutable node (same id,
     * content appended). Switches away from thinking accumulation.
     */
    private textToNode(event: TextEvent): DocumentNode | null {
        if (event.before !== undefined || event.ownRow) return this.apartRow(event);
        if (event.after && !this.takeMadeWay()) return null;
        if (event.replaces !== undefined) {
            const row = rowMadeWhole(this.currentTextNode, event.replaces, event.content);
            if (row) this.currentTextNode = row;
            return row && { ...row };
        }
        if (this.currentThinkingNode) this.releaseHeldJekts(); // thinking block ended
        this.currentThinkingNode = null;
        if (!this.currentTextNode) {
            this.currentTextNode = { type: "markdown", id: this.nextIdOf("node"), content: event.content };
        } else {
            this.currentTextNode = { ...this.currentTextNode, content: this.currentTextNode.content + event.content };
        }
        // The open row holds the mark itself, so the copy a later record returns still has it.
        if (this.fromContainer) (this.currentTextNode as WriterTag).fromContainer = true;
        return { ...this.currentTextNode };
    }

    /**
     * Convert thinking event to markdown node with metadata.
     * Consecutive thinking deltas accumulate into the same logical node.
     * Switches away from text accumulation.
     */
    private thinkingToNode(event: ThinkingEvent): DocumentNode | null {
        if (event.before !== undefined || event.ownRow) return this.apartRow(event);
        if (event.after && !this.takeMadeWay()) return null;
        if (event.replaces !== undefined) {
            const row = rowMadeWhole(this.currentThinkingNode, event.replaces, event.content);
            if (row) this.currentThinkingNode = row;
            return row && { ...row };
        }
        if (this.currentTextNode) this.releaseHeldJekts(); // text block ended
        this.currentTextNode = null;
        if (!this.currentThinkingNode) {
            // Stamped only on first creation of the clump — this is when the
            // clump started, not when it was last extended. Matches
            // toolCallToNode()'s Date.now() convention. See
            // docs/specs/SPEC_TRANSCRIPT_NODE_HOVER_PEEK_2026_08_03.md §2.4:
            // this was a real gap — thinking clumps never got a timestamp at
            // all before, unlike every other node kind.
            //
            // Gated on !isReplay (reagent P2 on PR #2392): ThinkingEvent
            // carries no wire timestamp, so during history replay Date.now()
            // would just be "when this pane was reopened", not "when the
            // thought happened" — every replayed clump would misleadingly
            // show "just now". Leave it unset in that case; see isReplay's
            // own doc comment.
            this.currentThinkingNode = {
                type: "markdown",
                id: this.nextIdOf("node"),
                content: event.content,
                timestamp: this.isReplay ? undefined : Date.now(),
                metadata: { thinking: true },
            };
        } else {
            this.currentThinkingNode = { ...this.currentThinkingNode, content: this.currentThinkingNode.content + event.content };
        }
        if (this.fromContainer) (this.currentThinkingNode as WriterTag).fromContainer = true;
        return { ...this.currentThinkingNode };
    }

    /**
     * Normalize a `tool_chunk` stream event into a `ToolLogChunk`
     * payload suitable for the agent-document reducer's
     * `ToolChunkAppend` command. Defaults `timestamp` to receive time
     * when the provider didn't supply one. Pure / no side effects —
     * does NOT touch `pendingToolCalls` or the text/thinking
     * accumulators, since chunks live in their own append-only
     * buffer (see SPEC_TOOL_BLOCK_LIVE_LOG_2026_05_11.md §3.1).
     */
    parseToolChunkEvent(event: ToolChunkEvent, now: number = Date.now()): { toolId: string; chunk: ToolLogChunk } {
        return {
            toolId: event.id,
            chunk: {
                kind: event.kind,
                content: event.content,
                timestamp: event.timestamp ?? now,
            },
        };
    }

    /**
     * Convert tool call event to tool node (running state)
     */
    private toolCallToNode(event: ToolCallEvent): DocumentNode {
        // Store pending tool call for when result arrives
        this.pendingToolCalls.set(event.id, event);
        // Capture ONE call timestamp, reused by every branch below and by
        // toolResultToNode() later — a tool's "time" is when it was called,
        // not touched again on re-entry (AskUserQuestion's placeholder ->
        // fully-parsed upgrade calls this twice for the same id; only the
        // first call should seed it).
        //
        // Gated on !isReplay (reagent P2 on PR #2392, same reasoning as
        // thinkingToNode() above): ToolCallEvent carries no wire timestamp
        // either, so Date.now() during history replay would be "when this
        // pane was reopened", not "when the tool was actually called".
        // undefined here (never set in the map) flows through to every
        // return site below and to toolResultToNode()'s fallback read —
        // left unset rather than confidently wrong.
        if (!this.isReplay && !this.pendingToolTimestamps.has(event.id)) {
            this.pendingToolTimestamps.set(event.id, Date.now());
        }
        const callTimestamp = this.pendingToolTimestamps.get(event.id);

        // AskUserQuestion is a tool the agent calls to consult the human; it
        // blocks the turn on a tool_result. When the params are fully parsed
        // (input.questions[]), surface it as `awaiting_answer` so the question
        // panel renders. Until the questions array lands (the streaming
        // placeholder tool_call has empty params), keep it `running` — a later
        // fully-parsed tool_call with the same id upgrades it in place.
        // Spec: SPEC_ASK_USER_QUESTION_2026_06_15.md.
        if (event.tool === "AskUserQuestion") {
            const questions = (event.params as { questions?: unknown })?.questions;
            if (Array.isArray(questions) && questions.length > 0) {
                return {
                    type: "tool",
                    id: event.id,
                    tool: this.normalizeToolName(event.tool),
                    toolName: event.tool,
                    params: event.params,
                    status: "awaiting_answer",
                    collapsed: false,
                    get summary() { return `❓ ${t("streamParser.waitingForAnswer")}`; },
                    timestamp: callTimestamp,
                    question: {
                        type: "ask_user_question",
                        tool_use_id: event.id,
                        questions: questions as import("../../agent-model/types").AskUserQuestionItem[],
                        ...(this.isReplay ? {} : { live: true }),
                    },
                };
            }
        }

        const summary = this.generateToolSummary(event.tool, event.params);

        return {
            type: "tool",
            id: event.id,
            tool: this.normalizeToolName(event.tool),
            toolName: event.tool,
            params: event.params,
            status: "running",
            collapsed: false, // Show running tools
            summary,
            timestamp: callTimestamp,
        };
    }

    /**
     * Convert tool result event to tool node (completed state)
     *
     * NOTE: This replaces the running tool node with same ID
     */
    private toolResultToNode(event: ToolResultEvent): DocumentNode {
        const toolCall = this.pendingToolCalls.get(event.id);
        const params = toolCall?.params || {};
        // Prefer tool name from the pending call (set during tool_use) over
        // event.tool which may be "Unknown" when the API doesn't include it.
        const toolName = (event.tool && event.tool !== "Unknown") ? event.tool : (toolCall?.tool || "Unknown");
        // Carry over the ORIGINAL call time (reagent P1 on PR #2392) — without
        // this, the node built here had no timestamp at all, and
        // useAgentStream.ts's generic "stamp a receive time" backfill filled
        // it in with the RESULT's arrival time instead, so a completed tool's
        // peek tooltip (the only state it's ever actually visible in — see
        // ToolBlock.tsx's `disable`) showed "when did this finish" mislabeled
        // as "when was this called". Falls back to now() only LIVE (never
        // during replay, reagent P2 — see isReplay's doc comment); a live
        // tool_result with no matching pending call shouldn't happen, but a
        // fallback there is still more useful than none, whereas during
        // replay it would just be "when this pane was reopened" again.
        const callTimestamp = this.pendingToolTimestamps.get(event.id) ?? (this.isReplay ? undefined : Date.now());

        // Remove from pending
        this.pendingToolCalls.delete(event.id);
        this.pendingToolTimestamps.delete(event.id);

        const summary = this.generateToolSummary(toolName, params);

        return {
            type: "tool",
            id: event.id,
            tool: this.normalizeToolName(toolName),
            toolName,
            params,
            status: event.status,
            duration: event.duration,
            result: event.result,
            ...(this.sourceLine ? { resultSource: this.sourceLine } : {}),
            // Collapse on EVERY terminal state (success or failure).
            // The ✗ icon + red border-left in ToolBlock signal
            // failure at a glance; the user's feedback was that
            // failed-tool panels staying open forever cluttered the
            // pane. They get the same 5s post-completion hold as
            // successes — long enough to read the last lines, then
            // collapse to the single-line ✗ row with hover-to-peek.
            collapsed: true,
            summary,
            timestamp: callTimestamp,
        };
    }

    /**
     * The transcript line of the record about to be parsed, or null when it
     * isn't known. Callers set it before each record and clear it after.
     */
    setSourceLine(source: ToolResultSource | null): void {
        this.sourceLine = source;
    }

    private idLine: number | null = null;
    private idGen: string | undefined;
    private idLineSeq = 0;
    /**
     * The transcript line (and generation, when known) the next events come
     * from, for ids (`nextIdOf`): history reads and the live loop set it per
     * line; null keeps the counter ids.
     * SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13.md §2.
     *
     * Known limit: a text or thinking run gets its id from the line it starts
     * on as far as this parse can see. A read that begins partway through a
     * run (a window not cut at a turn boundary) anchors that one row on its
     * first line read, so its id can differ from another read's.
     */
    setIdLine(line: number | null, gen?: string): void {
        if (line !== this.idLine || gen !== this.idGen) this.idLineSeq = 0;
        this.idLine = line;
        this.idGen = gen;
    }

    /**
     * Set the current agent ID for proper direction detection
     */
    setAgentId(agentId: string): void {
        this.currentAgentId = agentId;
    }

    /**
     * Convert agent message event to agent message node
     */
    private agentMessageToNode(event: AgentMessageEvent): DocumentNode {
        // Determine direction based on current agent ID
        // If we are the recipient (to === currentAgentId), it's incoming
        // If we are the sender (from === currentAgentId), it's outgoing
        const direction: "incoming" | "outgoing" =
            this.currentAgentId && event.to === this.currentAgentId
                ? "incoming"
                : "outgoing";

        const methodIcon = AGENT_MESSAGE_ICONS[event.method] || "📨";
        const directionIcon = DIRECTION_ICONS[direction];

        const summary = () =>
            direction === "incoming"
                ? `${directionIcon} ${t("streamParser.messageFrom", { from: event.from, method: event.method })}`
                : `${methodIcon} ${t("streamParser.messageTo", { to: event.to, method: event.method })}`;

        return {
            type: "agent_message",
            id: this.nextIdOf("msg"),
            from: event.from,
            to: event.to,
            message: event.message,
            method: event.method,
            direction,
            timestamp: event.timestamp || Date.now(),
            collapsed: direction === "outgoing", // Collapse outgoing, expand incoming
            get summary() { return summary(); },
        };
    }

    /**
     * Convert user message event to user message node.
     *
     * Detects the auto-generated startup payload by the literal
     * `# Session Context` heading that `buildStartupPayload` emits
     * as line 1. The flag drives `UserMessageBlock` to render
     * collapsed-by-default with hover-expand + click-to-pin
     * (mirrors the ToolBlock pattern). Heuristic is one regex
     * matched against the heading; any future rename in
     * `buildStartupPayload.ts` needs to update both atomically —
     * pinned by the L1 test on this method.
     *
     * Spec:
     * `docs/specs/SPEC_USER_INPUT_VISIBILITY_AND_STARTUP_COLLAPSE_2026_05_24.md`.
     */
    private userMessageToNodes(event: UserMessageEvent): DocumentNode[] {
        // Checked FIRST, ahead of tryParseJekt — a reinjection message can
        // never also be a jekt block (composeReinjectionMessage's own fixed
        // <system-reminder> wrapper doesn't match JEKT_BLOCK_RE), so order
        // doesn't matter for correctness, but checking the marker that also
        // flips replay-suppression state first keeps this method's control
        // flow in one place rather than splitting it around tryParseJekt.
        const reinjection = this.tryParseMemoryReinjection(event);
        if (reinjection) {
            this.hidingUntilNextUserMessage = true;
            return [reinjection];
        }
        // A genuine user turn ends whatever hidden window was open — even
        // one this same event.type check just confirmed isn't itself
        // another reinjection.
        this.hidingUntilNextUserMessage = false;

        // A record srv signed says what it is: the container is its origin's, whatever the text says.
        if (event.origin) return this.typedMessageToNodes(event, event.origin);

        // A turn the CLI wrote itself (a task notification, a system reminder, a hook's output) is
        // automated: a note, never the human's style (cli-wrappers.ts, INTERIM text parsing).
        const cli = parseCliTurn(event.message);
        if (cli) {
            if (cli.text === "") return [];
            return [
                {
                    type: "system_note",
                    id: this.nextIdOf("note"),
                    text: cli.text,
                    source: "cli",
                    raw: event.message,
                    timestamp: event.timestamp || (this.isReplay ? undefined : Date.now()),
                },
            ];
        }

        // srv's own notes ride after the message (or arrive alone): they get
        // their own nodes, so neither the note nor the jekt it follows can take
        // the human's style (system-notes.ts, INTERIM text parsing).
        const { head, notes, delay } = splitSystemNotes(event.message);
        if (notes.length === 0 && head === event.message) return [this.untypedOrAsIs(event, this.messageToNode(event))];
        const base: UserMessageEvent = { ...event, message: head };
        const stamp = event.timestamp || (this.isReplay ? undefined : Date.now());
        const nodes: DocumentNode[] = head.trim() ? [this.untypedOrAsIs(event, this.messageToNode(base))] : [];
        notes.forEach((text, i) =>
            nodes.push({
                type: "system_note",
                id: this.nextIdOf("note"),
                text,
                ...(delay && nodes.length === 0 && i === 0 ? { delay } : {}),
                ...(stamp ? { timestamp: stamp } : {}),
            })
        );
        return nodes;
    }

    /**
     * A user record with no verified origin, from a provider srv writes the record for: whatever the
     * text parse made of it, it is never the human's turn. A jekt keeps its bubble (the parse moved
     * it to a more specific container), and so does AgentMux's own setup prompt (its muted line);
     * the rest is an "Earlier message" (§7).
     */
    private untypedOrAsIs(event: UserMessageEvent, node: DocumentNode): DocumentNode {
        if (!event.untyped || node.type !== "user_message" || node.isStartup) return node;
        return {
            type: "system_note",
            id: this.nextIdOf("note"),
            text: node.message,
            source: "earlier",
            ...(node.attachments?.length ? { attachments: node.attachments } : {}),
            ...(node.timestamp ? { timestamp: node.timestamp } : {}),
        };
    }

    /**
     * A record whose origin srv signed (the translator passes it on only when the signature held).
     * The origin picks the container; the text only fills it. The human's own words keep the human
     * style, a Swarm broadcast keeps it with its label, and every other kind is a container.
     */
    private typedMessageToNodes(event: UserMessageEvent, origin: MessageOrigin): DocumentNode[] {
        const stamp = origin.sent_ms || event.timestamp || (this.isReplay ? undefined : Date.now());
        const notes = event.notes ?? [];
        // srv puts its notes after the message ("\n\n" and one per line): the signed list says which
        // part of the text they are, so a line in the message that looks like one stays the message.
        const tail = notes.length ? "\n\n" + notes.join("\n") : "";
        const message = tail && event.message.endsWith(tail) ? event.message.slice(0, -tail.length) : event.message;
        const nodes: DocumentNode[] = [];
        const kind = origin.kind;
        if (kind === "system" && STARTUP_HEADING_RE.test(message)) {
            // srv records the pane's own start-up document, and the opening update, as the system's words: the
            // same one muted setup line as when it arrives as the person's turn (SetupNote).
            nodes.push({
                type: "user_message",
                id: this.nextIdOf("user"),
                message,
                timestamp: stamp,
                isStartup: true,
                system: true,
            });
        } else if (kind === "user" || kind === "broadcast") {
            const broadcast = kind === "broadcast" ? parseBroadcastHeader(message) : null;
            const { text, attachments } = splitAttachedImages(broadcast ? broadcast.body : kind === "user" ? stripUserMark(message) : message);
            nodes.push({
                type: "user_message",
                id: this.nextIdOf("user"),
                message: text,
                ...(attachments.length > 0 ? { attachments } : {}),
                ...(kind === "broadcast"
                    ? { broadcast: { ...(broadcast?.recipients ? { recipients: broadcast.recipients } : {}), ...(broadcast?.msgId ? { msgId: broadcast.msgId } : {}) } }
                    : {}),
                ...(event.fromDevice ? { fromDevice: event.fromDevice } : {}),
                timestamp: stamp,
                // A record from before srv marked the start-up document as the system's still has the person as its
                // sender; the pane shows it as the setup line, not as their words.
                ...(kind === "user" && STARTUP_HEADING_RE.test(message) ? { isStartup: true, system: true } : { isStartup: false }),
            });
        } else {
            // A late message has srv's "(sent .., delivered ..)" in front of it; the typed times say the same.
            const { head, delay } = splitSystemNotes(message);
            const body = delay ? head : message;
            const jekt = kind === "agent" || kind === "service" ? this.tryParseJekt({ ...event, message: body }) : null;
            if (jekt) {
                nodes.push({
                    ...jekt,
                    // The signed values, not the marker's: they are the same for a record srv wrote.
                    ...(origin.from ? { from: origin.from } : {}),
                    ...(origin.tier ? { tier: origin.tier } : {}),
                    ...(origin.delivery ? { deliveryTier: origin.delivery } : {}),
                    ...(origin.trust ? { trust: origin.trust } : {}),
                    ...(origin.msg_id ? { msgId: origin.msg_id } : {}),
                    ...(origin.sent_ms ? { timestamp: origin.sent_ms } : {}),
                    ...(origin.held_for_s !== undefined ? { heldForSecs: origin.held_for_s } : {}),
                });
            } else {
                const supervisor = kind === "supervisor" ? parseSupervisorHeader(body) : null;
                nodes.push({
                    type: "system_note",
                    id: this.nextIdOf("note"),
                    text: supervisor ? supervisor.body : body.replace(/^\[AgentMux\] /, ""),
                    origin,
                    get detail() { return supervisor ? t("streamParser.supervisorTurn", { mode: supervisor.mode, n: String(supervisor.n), of: String(supervisor.of) }) : undefined; },
                    ...(delay ? { delay } : {}),
                    ...(stamp ? { timestamp: stamp } : {}),
                });
            }
        }
        notes.forEach((text) =>
            nodes.push({
                type: "system_note",
                id: this.nextIdOf("note"),
                text: text.replace(/^\[AgentMux\] /, ""),
                origin: { kind: "system" },
                ...(stamp ? { timestamp: stamp } : {}),
            })
        );
        return nodes;
    }

    /** One user turn's message (a jekt block, a broadcast, the human's own words), with no notes in it. */
    private messageToNode(event: UserMessageEvent): DocumentNode {
        const jekt = this.tryParseJekt(event);
        if (jekt) return notChecked(jekt); // no origin srv verified (that is `typedMessageToNodes`)

        // A Swarm broadcast: show the user's words with a "Broadcast" note, not the
        // header line srv put in front of them.
        const broadcast = parseBroadcastHeader(event.message);
        // A Swarm Supervisor continuation: the same, with a "Supervisor" note.
        const supervisor = broadcast ? null : parseSupervisorHeader(event.message);
        const messageText = broadcast ? broadcast.body : supervisor ? supervisor.body : stripUserMark(event.message);
        const isStartup = !broadcast && !supervisor && STARTUP_HEADING_RE.test(stripUserMark(event.message));
        // A message sent with images carries the backend's <attached_images>
        // list; show the user's own text with thumbnails instead.
        const { text, attachments } = splitAttachedImages(messageText);
        return {
            type: "user_message",
            id: this.nextIdOf("user"),
            message: text,
            ...(attachments.length > 0 ? { attachments } : {}),
            ...(broadcast
                ? { broadcast: { ...(broadcast.recipients ? { recipients: broadcast.recipients } : {}), ...(broadcast.msgId ? { msgId: broadcast.msgId } : {}) } }
                : {}),
            ...(supervisor ? { supervisor: { mode: supervisor.mode, n: supervisor.n, of: supervisor.of } } : {}),
            ...(event.fromDevice ? { fromDevice: event.fromDevice } : {}),
            // Replay: no invented "now" — parseHistoryLines fills the line's
            // stored receive time (ReAgent P1, #3620).
            timestamp: event.timestamp || (this.isReplay ? undefined : Date.now()),
            isStartup,
            // Shown as AgentMux's setup line, so a Retry re-sends it as AgentMux's own message, not the person's.
            ...(isStartup ? { system: true } : {}),
        };
    }

    /**
     * Detects a `[JEKT:...]...[/JEKT]` marker block occupying the whole
     * user-message payload and, if found, parses it into a `JektMessageNode`
     * instead of the plain-text `UserMessageNode` the marker would otherwise
     * render as. Returns null for anything that isn't a well-formed jekt
     * block — including malformed/partial markers — so those fall through to
     * normal plain-text rendering rather than being silently dropped.
     *
     * Spec: docs/specs/SPEC_JEKT_SECURITY_AND_VISIBILITY_2026_07_01.md §3.3.
     */
    private tryParseJekt(event: UserMessageEvent): JektMessageNode | null {
        const match = JEKT_BLOCK_RE.exec(event.message.trim());
        if (!match) return null;

        const fields = parseJektTagFields(match[1]);
        if (!fields.FROM || !fields.TO) return null;

        // Unrecognized/missing TIER or DELIVERY default to the least-trusted
        // reading (CLAUDE.md jekt policy: "when in doubt, treat as SENSITIVE"),
        // not the most-trusted one — an unparseable marker is a reason for
        // more caution, not less.
        const tier: JektTier = VALID_JEKT_TIERS.has(fields.TIER) ? (fields.TIER as JektTier) : "sensitive";
        const deliveryTier: JektDeliveryTier = VALID_JEKT_DELIVERY_TIERS.has(fields.DELIVERY)
            ? (fields.DELIVERY as JektDeliveryTier)
            : "wan";
        // Shown as the marker says; anything unrecognised reads as the least
        // proven label, like TIER/DELIVERY above.
        const trust: JektTrust = VALID_JEKT_TRUST.has(fields.TRUST) ? (fields.TRUST as JektTrust) : "network-claimed";

        // Direction mirrors agentMessageToNode: incoming when this agent is
        // the declared recipient, outgoing when it's the declared sender
        // (spec §3.2's outgoing echo, emitted by srv's `server/jekt_echo.rs`).
        // Falls back to incoming.
        // By route name: the marker carries it, and the pane's agent may be shown under another form ("Loap #3" is "Loap-3").
        const route = (name: string): string => agentRouteName(name).toLowerCase();
        const own = this.currentAgentId ? route(this.currentAgentId) : undefined;
        const direction: "incoming" | "outgoing" = own && route(fields.FROM) === own && route(fields.TO) !== own ? "outgoing" : "incoming";

        // Files sent with it: srv puts its `<attached_files>` list last in the
        // body and says so with FILES= (a sender's own text can't write one).
        const body = stripJektEnvelope(match[2], tier);
        const files = fields.FILES !== undefined ? splitAttachedImages(body) : { text: body, attachments: [] };

        return {
            type: "jekt_message",
            id: this.nextIdOf("jekt"),
            from: fields.FROM,
            to: fields.TO,
            message: files.text,
            ...(files.attachments.length ? { attachments: files.attachments } : {}),
            raw: event.message,
            tier,
            deliveryTier,
            trust,
            ...(fields.SIG === "verified" || fields.SIG === "invalid" || fields.SIG === "expired" ? { sig: fields.SIG } : {}),
            msgId: fields.MSGID || "",
            priority: fields.PRIORITY === "urgent" ? "urgent" : "normal",
            direction,
            ...(fields.ESCALATE === "required" || fields.ESCALATE === "none" ? { escalate: fields.ESCALATE } : {}),
            ...(this.isReplay ? { replayed: true as const } : {}),
            ...heldTiming(fields, event.timestamp || (this.isReplay ? undefined : Date.now())),
        } as JektMessageNode;
    }

    /**
     * Detects a hidden memory-reinjection turn re-encountered as a plain
     * user-role event — the replay-time counterpart to tryParseJekt, same
     * "special marker occupying the whole user-message payload" shape.
     * Delegates the actual recognition/reconstruction to
     * `memory-reinjection.ts`'s `buildMemoryReinjectionNodeFromReplay`
     * (shared, so this parser and any future replay-adjacent consumer can't
     * independently drift on what counts as a valid reinjection message —
     * same rationale `compact-boundary.ts` was extracted for). Returns
     * `null` for anything that isn't a well-formed match, so an ordinary
     * message that happens to start with `<system-reminder>` for some other
     * reason still falls through to normal plain-text rendering.
     *
     * Spec: docs/specs/SPEC_HIDDEN_MEMORY_REINJECTION_AFTER_COMPACTION_2026_09_22.md §3.2.
     */
    private tryParseMemoryReinjection(event: UserMessageEvent): MemoryReinjectionNode | null {
        return buildMemoryReinjectionNodeFromReplay(event.message, {
            eventTimestamp: event.timestamp || Date.now(),
        });
    }

    /** Inline API error node — surfaced when the CLI result frame carries is_error:true. */
    private errorResultToNode(event: ErrorResultEvent): AgentErrorNode {
        return {
            type: "agent_error",
            id: this.nextIdOf("error"),
            code: event.code,
            message: event.message,
        };
    }

    /**
     * Plain-text summary: icon, tool name, detail. No status glyph or
     * duration — both change after parse time, and ToolBlock renders them
     * from the node's live fields (see ToolNode.summary).
     */
    private generateToolSummary(tool: string, params: Record<string, any>): string {
        const node = { tool: this.normalizeToolName(tool), toolName: tool, params };
        const icon = toolIcon(node);
        const detail = toolDetailOf(node);
        return detail ? `${icon} ${tool} ${detail}` : `${icon} ${tool}`;
    }

    /**
     * Normalize tool name to known type
     */
    private normalizeToolName(tool: string): ToolNode['tool'] {
        const normalized = tool.charAt(0).toUpperCase() + tool.slice(1).toLowerCase();
        const knownTools = ["Read", "Edit", "Bash", "Write", "Grep", "Glob", "Task", "Agent", "Workflow"];

        return knownTools.includes(normalized) ? (normalized as ToolNode['tool']) : "Other";
    }

    /**
     * Reset parser state
     */
    reset(): void {
        this.buffer = "";
        this.nodeIdCounter = 0;
        this.pendingToolCalls.clear();
        this.pendingToolTimestamps.clear();
        this.currentTextNode = null;
        this.currentThinkingNode = null;
        this.heldJekts = [];
        this.releasedJekts = [];
        // skipIds intentionally NOT cleared — a `reset()` typically
        // follows a `StreamTruncate` (the snapshot's nodes are gone
        // from the doc) but we keep the original skip-set out of
        // caution. The counter restarts at 0 and the loop skips
        // anything that was in the snapshot, even if those ids no
        // longer exist in the document. Cost: a few wasted counter
        // increments at worst. Benefit: callers can't accidentally
        // re-introduce the collision by triggering a reset.
    }
}
