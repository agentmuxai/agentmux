// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent pane's position in its transcript stream — the consumer side of
 * Phase 5a (docs/specs/SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md
 * §6.3.7 item 7).
 *
 * Every transcript append event names where its records landed, per stream
 * (`pos: [{ stream, gen, line, lines }]`). The cursor pins one stream — the
 * one the pane's history reads were served from — and keeps `next`, the next
 * line it expects:
 *
 * - `line < next`: already seen (a duplicate), dropped.
 * - `line == next`: delivered to the parser.
 * - `line > next`: a gap — lines another writer appended (another block of
 *   the same agent, another srv instance), or events lost while the socket
 *   was down. The cursor reads `[next, line)` with `expectGen`, delivers it,
 *   then the event. Events arriving meanwhile wait behind the read, so the
 *   parser always sees lines in order.
 *
 * Until the history load says where it ended (`settle`), events are held:
 * delivering them first would put live records above the history they
 * follow, and history covering them would repeat them.
 *
 * Anything the cursor can't place — an event without a position for the
 * pinned stream (an uncounted file, a failed mirror) — is delivered as
 * before 5a, and counted.
 *
 * Pure (no Solid, no RPC): `useAgentStream` supplies the effects.
 */

import { base64ToArray } from "@/util/util";

/** Where one append's records landed in one stream: lines `line .. lines`. */
export interface StreamPos {
    stream: string;
    gen: string;
    line: number;
    lines: number;
}

/** The part of a `blockfile` event the cursor reads. */
export interface TranscriptFileEvent {
    fileop: string;
    data64?: string;
    pos?: StreamPos[];
    echo?: string;
    /** On a `truncate` that moves to another transcript (a remote pane's feed): the line its shown part starts at. */
    startsAt?: number;
}

/** Where the history load ended: it showed lines `< next` of `stream`/`gen`. */
interface CursorPin {
    stream: string;
    gen: string;
    next: number;
}

export interface CursorReadResult {
    lines: string[];
    stream?: string;
    gen?: string;
    genMismatch?: boolean;
    /** Beside `genMismatch`: where line `offset + limit` of the generation asked for is in `gen`, when srv can tell. */
    offset?: number;
}

export interface TranscriptCursorDeps {
    /**
     * Parse complete records (newline-terminated) as live input. `from`:
     * where the first record sits in the transcript, when the cursor knows
     * (a positioned event or a gap read), so tool nodes can record their
     * result's line (SPEC_AGENT_PANE_TOOL_RESULT_UNLOADING_2026_10_01.md §3.2).
     */
    deliver(text: string, from?: { stream: string; gen: string; line: number }): void;
    /**
     * An echo's records (the user's own message, already on screen). Not
     * parsed; handed over so the pane can pair it with the node it echoes.
     */
    echo(text: string, from?: { gen: string; line: number }): void;
    /**
     * Whether a line read to fill a gap is the echo of a message this pane
     * already shows (its echo event was lost). Such a line is dropped.
     */
    isOwnEcho(line: string, at?: { gen: string; line: number }): boolean;
    /** A `truncate`, `replace` or `delete` of the stream: today's reset. */
    reset(fileop: "truncate" | "replace" | "delete", startsAt?: number): void;
    /** Read lines `[offset, offset + limit)` of generation `expectGen`. */
    readRange(offset: number, limit: number, expectGen: string): Promise<CursorReadResult>;
    log(message: string, level?: "warn"): void;
    /**
     * True while nobody can see the pane. Events are then only queued (no decode, no parse), and `wake` is asked to
     * drain them later in one pass; `release` drains them at once. Absent: records are always placed on arrival.
     */
    hold?(): boolean;
    /** Asks for `drain` to run later, while held (the app-wide scheduler's slow, one-pane-a-frame slot). */
    wake?(drain: () => void): void;
}

import type { TranscriptCursorStats } from "@/app/agent-model/transcript-stats";

/**
 * Largest gap filled by reading. A bigger one (a pane waking after hours
 * behind a busy shared zone) is skipped: its lines stay on disk and appear on
 * the next load, rather than parsing thousands of lines at once.
 */
export const GAP_FILL_MAX_LINES = 5_000;
/** So often a generation is asked for the pinned place. Not once: srv gives the same answer when it can't read its maps for a moment. */
const MAX_MISSES = 3;
/** Lines per read while filling a gap. */
const GAP_FILL_CHUNK_LINES = 1_000;

/** A line count of the served stream, as `BlockfileLineCountCommand` answers it. */
export interface LineCount {
    count: number;
    stream?: string;
    gen?: string;
}

type Item =
    | { kind: "event"; ev: TranscriptFileEvent }
    | { kind: "count"; count: number; stream: string; gen: string }
    | { kind: "catchUp"; read: () => Promise<LineCount>; done: () => void }
    | { kind: "caughtUp"; done: () => void };

/** A line number, and the generation it counts in. */
type Place = { gen: string; line: number };

/** An event's place. `rewritten`: the file was rewritten after the event, so its lines there may not be the event's records. */
type EventPlace = StreamPos & { rewritten?: boolean };

/**
 * What the cursor knows before its first positioned event, when the history
 * load didn't name a position: `empty` — history showed nothing, so a first
 * event past line 0 is a gap; `unknown` — no idea, start at the first event.
 */
type Unpinned = "empty" | "unknown";

export class TranscriptCursor {
    private pin: CursorPin | null = null;
    private unpinned: Unpinned = "unknown";
    private settled = false;
    private queue: Item[] = [];
    private draining = false;
    private disposed = false;
    /** Records of one drain pass, waiting to go to the parser as one text (see `deliver`). */
    private batch: { text: string; from?: { stream: string; gen: string; line: number } } | null = null;
    private batching = false;
    /** A drain has been asked of `wake` and has not run yet. */
    private wakeAsked = false;
    /** How often in a row the pinned place was not found in `gen`. */
    private missed = { gen: "", times: 0 };
    /** A record of the stream was delivered without its place, so what follows `next` may be on screen already. */
    private placeUnsure = false;
    readonly stats: TranscriptCursorStats = {
        delivered: 0,
        duplicates: 0,
        gapsFilled: 0,
        gapLinesFilled: 0,
        linesSkipped: 0,
        unpositioned: 0,
        genChanges: 0,
        echoes: 0,
        ownEchoesDropped: 0,
    };

    private idle?: () => void;

    constructor(private readonly deps: TranscriptCursorDeps) {}

    /** Whether records still wait to be placed: held, not yet settled, or behind a read. */
    busy(): boolean {
        return this.draining || this.queue.length > 0;
    }

    /** `cb` runs after each pass that leaves nothing waiting, whether or not it placed anything. */
    whenIdle(cb: () => void): void {
        this.idle = cb;
    }

    /** The pinned position, for tests and diagnostics. */
    position(): Readonly<CursorPin> | null {
        return this.pin ? { ...this.pin } : null;
    }

    isSettled(): boolean {
        return this.settled;
    }

    /**
     * The history load finished. `pin`: it showed lines `< next` of that
     * stream and generation. `"empty"`: it showed nothing (an empty or
     * missing file). `null`: it can't say (failed, or a snapshot without
     * line positions). Only the first call counts.
     */
    settle(pin: CursorPin | "empty" | null): void {
        if (this.settled || this.disposed) return;
        this.settled = true;
        if (pin && pin !== "empty") {
            this.pin = { ...pin };
        } else {
            this.unpinned = pin === "empty" ? "empty" : "unknown";
        }
        this.requestDrain();
    }

    push(ev: TranscriptFileEvent): void {
        if (this.disposed) return;
        this.queue.push({ kind: "event", ev });
        this.requestDrain();
    }

    /**
     * The pane is visible again: what it held is placed now, in one pass. A pane that was never held has nothing
     * queued, so this is a no-op for it.
     */
    release(): void {
        this.wakeAsked = false; // the caller withdraws the scheduler's request
        this.drain(true);
    }

    /** How many items wait to be placed, for tests and diagnostics. */
    queued(): number {
        return this.queue.length;
    }

    /**
     * A line count read for the pinned stream (the poll): lines below
     * `count` that no event brought are read now. Lines another writer
     * appends to a shared zone arrive this way.
     */
    observeCount(count: number, stream: string, gen: string): void {
        if (this.disposed) return;
        this.queue.push({ kind: "count", count, stream, gen });
        this.requestDrain();
    }

    /**
     * The socket reconnected: events may have been lost. The line count is read and the gap filled before anything
     * that arrives from now on is placed. Without this the fragments of the next reply, which carry no position, are
     * drawn above the lines the pane missed, until the reply's complete line shows the gap.
     * Resolves once those lines, and the events that came meanwhile, are delivered, or could not be read.
     */
    catchUp(read: () => Promise<LineCount>): Promise<void> {
        if (this.disposed) return Promise.resolve();
        return new Promise((done) => {
            this.queue.push({ kind: "catchUp", read, done });
            this.requestDrain();
        });
    }

    dispose(): void {
        this.disposed = true;
        const dropped = this.queue;
        this.queue = [];
        for (const item of dropped) if (item.kind === "catchUp" || item.kind === "caughtUp") item.done();
    }

    /** Place the queue now, or, while the pane is held, ask to be drained later. */
    private requestDrain(): void {
        if (this.held()) {
            // One request at a time: a burst of events while held asks once.
            if (this.settled && !this.draining && !this.wakeAsked) {
                this.wakeAsked = true;
                this.deps.wake!(() => {
                    this.wakeAsked = false;
                    this.drain(true);
                });
            }
            return;
        }
        this.drain();
    }

    private held(): boolean {
        return !!this.deps.hold && !!this.deps.wake && this.deps.hold();
    }

    /**
     * Handles queued items in order. Synchronous until an item needs a read;
     * then the rest wait for it, and draining resumes when it settles. The
     * records one pass places go to the parser as one text where their
     * positions run on, so a pass that catches up many events (a pane that was
     * held, or a burst) is one parse, not one per event.
     * `force`: the pane was held and is now being drained.
     */
    private drain(force = false): void {
        if (this.draining || !this.settled) return;
        if (!force && this.held()) return;
        this.draining = true;
        this.batching = true;
        try {
            while (this.queue.length > 0 && !this.disposed) {
                const item = this.queue.shift()!;
                let pending: Promise<void> | void;
                try {
                    pending =
                        item.kind === "event" ? this.handleEvent(item.ev)
                        : item.kind === "count" ? this.handleCount(item)
                        : item.kind === "catchUp" ? this.handleCatchUp(item.read).finally(() => this.caughtUp(item.done))
                        : item.done();
                } catch (err) {
                    // A parser throw mustn't wedge the queue: the item is consumed
                    // (its lines were counted before delivery), the rest go on.
                    this.logError(err);
                    continue;
                }
                if (pending) {
                    this.flushBatch();
                    pending.catch((err) => this.logError(err)).finally(() => {
                        this.draining = false;
                        this.requestDrain();
                    });
                    return;
                }
            }
            this.flushBatch();
        } finally {
            this.batching = false;
        }
        this.draining = false;
        if (this.queue.length === 0) this.idle?.();
    }

    /** Sends the waiting records on now: at the end of a pass, and before anything that must not overtake them. */
    private flushBatch(): void {
        const b = this.batch;
        if (!b) return;
        this.batch = null;
        try {
            this.deps.deliver(b.text, b.from);
        } catch (err) {
            this.logError(err);
        }
    }

    private logError(err: unknown): void {
        this.deps.log(`transcript cursor: ${(err as any)?.message ?? String(err)}`, "warn");
    }

    private handleEvent(ev: TranscriptFileEvent): Promise<void> | void {
        if (ev.fileop === "truncate" || ev.fileop === "delete") {
            this.flushBatch();
            this.deps.reset(ev.fileop, ev.startsAt);
            // The stream starts again from nothing, or joins another transcript where the feed starts showing it:
            // the lines before that are read by scrolling up.
            this.pin = null;
            this.unpinned = ev.startsAt === undefined ? "empty" : "unknown";
            return;
        }
        if (ev.fileop === "replace") {
            this.flushBatch();
            this.deps.reset("replace");
            // The new content is history, not live: join after it.
            const p = this.pick(ev.pos);
            this.pin = p ? { stream: p.stream, gen: p.gen, next: p.lines } : null;
            this.unpinned = "unknown";
            return;
        }
        if (ev.fileop !== "append" || !ev.data64) return;

        let p = this.pick(ev.pos);
        if (!p) {
            this.stats.unpositioned++;
            if (ev.pos?.length) this.placeUnsure = true;
            if (ev.echo) {
                this.stats.echoes++;
                this.flushBatch();
                this.deps.echo(decode(ev.data64));
                return;
            }
            this.deliver(decode(ev.data64));
            return;
        }

        if (!this.pin) {
            this.pin = { stream: p.stream, gen: p.gen, next: this.unpinned === "empty" ? 0 : p.line };
            this.placeUnsure = false;
        } else {
            p = this.migrate(ev.pos!, p);
            if (p.gen !== this.pin.gen) {
                const at = p;
                if (!this.placeUnsure) return this.meet(at).catch((err) => this.joinUnread(at, err)).then((met) => met && this.place(ev, met));
                p = this.join(at);
            }
        }
        return this.place(ev, p);
    }

    /** Puts the event's records where `p` says, in the pinned generation: after the lines missing before them. */
    private place(ev: TranscriptFileEvent, p: EventPlace): Promise<void> | void {
        const pin = this.pin;
        if (!pin) return;
        if (p.lines <= pin.next) {
            this.stats.duplicates++;
            return;
        }
        // An echo is the person's own message, which a rewrite keeps as it is; read, it could be drawn a second time.
        if (p.rewritten && !ev.echo) return this.fill(pin.next, p.lines);
        if (p.line > pin.next) return this.fill(pin.next, p.line).then(() => this.applyAfterFill(ev, p));
        this.apply(ev, p);
    }

    /** The event's own turn, once the lines before it are read. The file may have been rewritten meanwhile. */
    private async applyAfterFill(ev: TranscriptFileEvent, p: StreamPos): Promise<void> {
        if (this.disposed || !this.pin) return;
        if (this.pin.gen === p.gen) return this.apply(ev, p);
        // When its place can't be read, its lines come with the next gap.
        const met = await this.meet(p).catch(() => null);
        if (met) await this.place(ev, met);
    }

    /**
     * Where line `line` of generation `gen` is in the file as it is now. The server rewrites a transcript now and then
     * (the history pass drops a finished reply's fragments), which renumbers it under a new generation, and it keeps how.
     * Null when it can't say: the file was replaced by another one.
     */
    private async whereNow({ gen, line }: Place): Promise<Place | null> {
        const stream = this.pin?.stream;
        const res = await this.lookUp(line, 0, gen);
        if (!stream || res.stream !== stream || !res.gen) return null;
        if (!res.genMismatch) return res.gen === gen ? { gen, line } : null;
        return typeof res.offset === "number" ? { gen: res.gen, line: res.offset } : null;
    }

    /** A read that finds a place. Tried twice: without the place the lines up to the next event are lost. */
    private lookUp(offset: number, limit: number, gen: string): Promise<CursorReadResult> {
        return this.deps.readRange(offset, limit, gen).catch(() => this.deps.readRange(offset, limit, gen));
    }

    /** The pinned place in the file as it is now, null when it can't be found. */
    private async pinNow(pin: CursorPin): Promise<Place | null> {
        const { stream, gen, next } = pin;
        const [now, last] = await Promise.all([this.whereNow({ gen, line: next }), next > 0 ? this.whereNow({ gen, line: next - 1 }) : null]);
        if (!now || now.gen === gen || last?.gen !== now.gen || last.line !== now.line) return now;
        // The pane's last line is gone. The pieces of a reply of an ACP agent are joined into one line: a pane that had
        // some of them would show those twice. It goes on behind that line, and a reload shows the reply whole.
        const res = await this.lookUp(now.line, 1, now.gen);
        if (res.stream !== stream || res.gen !== now.gen || !isJoinedReply(res.lines[0])) return now;
        this.stats.linesSkipped++;
        return { gen: now.gen, line: now.line + 1 };
    }

    /**
     * The event's place `p` is in another generation than the pin: both are looked up in the file as it is now, and the
     * pin goes there. Answers the event's place there, or null when it is not to be placed. Its end is looked up too: a
     * rewrite can have dropped or joined some of its records.
     */
    private async meet(p: StreamPos): Promise<EventPlace | null> {
        // Looked up again when the file is rewritten between the two reads, or there is no answer (see MAX_MISSES).
        for (let tries = 0; tries < MAX_MISSES; tries++) {
            const pin = this.pin!;
            const mine = await this.pinNow(pin);
            if (this.disposed || this.pin !== pin) return null;
            if (!mine) continue;
            if (mine.gen !== pin.gen) this.follow(mine);
            // Not looked up: in a large file that is being appended to, srv can refuse that read.
            if (p.gen === mine.gen) return p;
            const at = this.pin;
            const [start, end] = await Promise.all([this.whereNow({ gen: p.gen, line: p.line }), this.whereNow({ gen: p.gen, line: p.lines })]);
            if (this.disposed || this.pin !== at) return null;
            // The pin is in the file as it is, so the event is of an older one: its line is read with the next gap.
            if (!start || !end) return null;
            if (start.gen === mine.gen && end.gen === mine.gen) {
                return { ...p, gen: mine.gen, line: start.line, lines: end.line, rewritten: true };
            }
        }
        return this.join(p);
    }

    /** The pinned place, renumbered. */
    private follow(to: Place): void {
        const pin = this.pin!;
        this.stats.genChanges++;
        this.deps.log(`transcript cursor: ${pin.stream} was rewritten ${pin.gen} → ${to.gen} (line ${pin.next} is ${to.line} now)`);
        this.pin = { stream: pin.stream, gen: to.gen, next: to.line };
    }

    /**
     * Another file, as far as the cursor can tell: replaced by a writer whose event this pane didn't get
     * (`agent:session:archive` deletes a shared zone with no block to announce it on). Nothing is carried across: the
     * cursor joins at this event, and never fills from the new file at the old one's line.
     */
    private join(p: StreamPos): StreamPos {
        this.stats.genChanges++;
        this.placeUnsure = false;
        this.deps.log(`transcript cursor: ${p.stream} generation changed ${this.pin?.gen} → ${p.gen} (joining at line ${p.line})`);
        this.pin = { stream: p.stream, gen: p.gen, next: p.line };
        return p;
    }

    /** The place could not be read, so the pane goes on at the event. What was before it is missing until a reload. */
    private async joinUnread(p: StreamPos, err: unknown): Promise<StreamPos | null> {
        const its = await this.whereNow({ gen: p.gen, line: p.line }).catch(() => null);
        const pin = this.pin;
        if (this.disposed || !pin) return null;
        // Of an older file: joined, it would take the pane back to lines it has. Its own come with the next gap.
        if (its && its.gen !== p.gen) return null;
        // At least: a rewrite only ever lowers a line's number.
        const missing = Math.max(0, p.line - pin.next);
        this.stats.linesSkipped += missing;
        this.deps.log(`transcript cursor: skipped ${missing} or more lines of ${p.stream} before ${p.gen} line ${p.line}: ${(err as any)?.message ?? String(err)}`, "warn");
        return this.join(p);
    }

    private handleCount(item: { count: number; stream: string; gen: string }): Promise<void> | void {
        const pin = this.pin;
        if (!pin || item.stream !== pin.stream) return;
        if (item.gen !== pin.gen) return this.countOfAnother(pin, item);
        if (item.count <= pin.next) return;
        return this.fill(pin.next, item.count);
    }

    /** A count in another generation: of the same transcript rewritten, which is followed, or of another file, which the next event joins. */
    private async countOfAnother(pin: CursorPin, item: { count: number; stream: string; gen: string }): Promise<void> {
        if (!(await this.followTo(pin, item.gen))) return;
        await this.handleCount(item);
    }

    /** Whether the pin could be moved to generation `gen` of its transcript. */
    private async followTo(pin: CursorPin, gen: string): Promise<boolean> {
        if (this.placeUnsure || (this.missed.gen === gen && this.missed.times >= MAX_MISSES)) return false;
        const mine = await this.pinNow(pin); // a failed read is tried again with the next count
        if (this.disposed || this.pin !== pin) return false;
        if (!mine) this.missed = { gen, times: this.missed.gen === gen ? this.missed.times + 1 : 1 };
        // Another than asked for: the count is an old one, or there is a newer file by now.
        if (mine?.gen !== gen) return false;
        this.follow(mine);
        return true;
    }

    private async handleCatchUp(read: () => Promise<LineCount>): Promise<void> {
        const { count, stream, gen } = await read();
        if (this.disposed || !stream || !gen) return;
        // First, as the lines that waiting events bring are numbered in the file as it is now.
        const pin = this.pin;
        if (pin && pin.stream === stream && pin.gen !== gen && !(await this.followTo(pin, gen))) return;
        // A line a waiting event will bring is left to it. Filled now it would be drawn before the fragments queued
        // ahead of that event, and then again from them.
        await this.handleCount({ count: Math.min(count, this.firstQueuedLine(stream, gen)), stream, gen });
    }

    /** The lines left to waiting events (`firstQueuedLine`) are not shown yet: `done` comes behind them. */
    private caughtUp(done: () => void): void {
        if (this.disposed || this.queue.length === 0) return done();
        this.queue.push({ kind: "caughtUp", done });
    }

    /** The first line of the stream that a queued append has still to bring; Infinity when none does. */
    private firstQueuedLine(stream: string, gen: string): number {
        // An append the cursor already has brings nothing, and must not hold back the lines after it.
        const have = this.pin?.next ?? 0;
        const lines = this.queue.map((item) => {
            if (item.kind !== "event" || item.ev.fileop !== "append") return Infinity;
            const p = item.ev.pos?.find((q) => q.stream === stream && q.gen === gen);
            return p && p.lines > have ? p.line : Infinity;
        });
        return lines.reduce((first, line) => Math.min(first, line), Infinity);
    }

    /**
     * The event's records, less any the cursor already has (a gap read can
     * run into an event whose own delivery was still in flight).
     */
    private apply(ev: TranscriptFileEvent, p: StreamPos): void {
        const pin = this.pin;
        if (this.disposed) return;
        // A reset or generation change while the gap was read: this event's
        // position no longer describes the pinned stream.
        if (!pin || pin.stream !== p.stream || pin.gen !== p.gen) return;
        if (p.lines <= pin.next) {
            this.stats.duplicates++;
            return;
        }
        let text = decode(ev.data64!);
        const firstLine = Math.max(p.line, pin.next);
        if (p.line < pin.next) {
            const records = splitRecords(text).slice(pin.next - p.line);
            text = records.length > 0 ? records.join("\n") + "\n" : "";
        }
        pin.next = p.lines;
        this.placeUnsure = false; // all before `next` is placed again
        if (!text) return;
        if (ev.echo) {
            this.stats.echoes++;
            this.flushBatch();
            this.deps.echo(text, { gen: p.gen, line: firstLine });
            return;
        }
        this.deliver(text, { stream: p.stream, gen: p.gen, line: firstLine });
    }

    /** Reads and delivers lines `[from, to)` of the pinned generation, and follows the file when it is rewritten meanwhile. */
    private async fill(from: number, to: number): Promise<void> {
        const pin = this.pin!;
        const { stream, gen } = pin;
        const skip = (why: string) => {
            // Still the same pin? Then move past the lines it can't have.
            if (this.pin === pin && pin.next < to) {
                this.stats.linesSkipped += to - pin.next;
                pin.next = to;
            }
            this.deps.log(`transcript cursor: skipped ${stream} lines [${from}, ${to}): ${why}`, "warn");
        };
        if (to - from > GAP_FILL_MAX_LINES) {
            skip(`gap of ${to - from} lines is over ${GAP_FILL_MAX_LINES}`);
            return;
        }
        let at = from;
        let filled = 0;
        while (at < to) {
            let res: CursorReadResult;
            try {
                res = await this.deps.readRange(at, Math.min(GAP_FILL_CHUNK_LINES, to - at), gen);
            } catch (err: any) {
                skip(`read failed: ${err?.message ?? String(err)}`);
                return;
            }
            if (this.disposed || this.pin !== pin) return;
            // In the same generation the lines are not held any more (a remote pane): looked up again, they would be asked for without end.
            if (res.genMismatch && res.gen !== gen && !this.placeUnsure) {
                const [mine, end] = await Promise.all([this.pinNow(pin), this.whereNow({ gen, line: to })]).catch(() => [null, null]);
                if (this.disposed || this.pin !== pin) return;
                if (mine && mine.gen !== gen && mine.gen === end?.gen) {
                    this.follow(mine);
                    if (end.line > mine.line) await this.fill(mine.line, end.line);
                    return;
                }
            }
            if (res.genMismatch || res.stream !== stream || res.gen !== gen) {
                skip(`read served ${res.stream ?? "?"}/${res.gen ?? "?"}${res.genMismatch ? " (generation gone)" : ""}`);
                return;
            }
            if (res.lines.length === 0) {
                skip("read returned no lines");
                return;
            }
            // Each kept line with its own number: dropping an echo would
            // otherwise shift the numbers of every line after it.
            const keep: Array<{ line: string; at: number }> = [];
            for (let i = 0; i < res.lines.length; i++) {
                const line = res.lines[i];
                if (this.deps.isOwnEcho(line, { gen, line: at + i })) {
                    this.stats.ownEchoesDropped++;
                } else {
                    keep.push({ line, at: at + i });
                }
            }
            // An event delivered meanwhile can't have moved `next`: events
            // wait behind this read. Only the lines past it are new.
            const lines = res.lines.length;
            at += lines;
            filled += lines;
            pin.next = Math.max(pin.next, at);
            for (const k of keep) this.deliver(k.line + "\n", { stream, gen, line: k.at });
        }
        this.placeUnsure = false;
        this.stats.gapsFilled++;
        this.stats.gapLinesFilled += filled;
    }

    private deliver(text: string, from?: { stream: string; gen: string; line: number }): void {
        this.stats.delivered++;
        if (!this.batching) {
            this.deps.deliver(text, from);
            return;
        }
        const b = this.batch;
        // Records with no position (the fragments of a reply in progress, which the store keeps in a live file and
        // the feed carries with none) follow each other in the batch as they arrived: there is nothing to number, and
        // one parse of a burst costs far less than one per event. A record with a position never joins them.
        if (b && !b.from && !from && b.text.endsWith("\n")) {
            b.text += text;
            return;
        }
        // Joins the waiting records only when it starts exactly where they end, line by line, so the parser numbers
        // every line as it would have if each event had come alone.
        if (
            b?.from && from && b.text.endsWith("\n") &&
            from.stream === b.from.stream && from.gen === b.from.gen &&
            from.line === b.from.line + countNewlines(b.text)
        ) {
            b.text += text;
            return;
        }
        this.flushBatch();
        this.batch = { text, from };
    }

    /**
     * The event's position in the pinned stream, or — before a pin — in the
     * stream the pane's reads are served from: the agent's global zone when
     * the event has one, else the block's own file, else a remote agent's feed.
     */
    private pick(pos: StreamPos[] | undefined): StreamPos | null {
        if (!pos || pos.length === 0) return null;
        if (this.pin) return pos.find((p) => p.stream === this.pin!.stream) ?? null;
        return (
            pos.find((p) => p.stream.startsWith("g:")) ??
            pos.find((p) => p.stream.startsWith("b:")) ??
            pos.find((p) => p.stream.startsWith("r:")) ??
            null
        );
    }

    /**
     * Pinned to the block's own file, and the agent's global zone now has
     * content too (its first write happened after this pane loaded): reads
     * are served from the global zone from now on, so follow it. Only at a
     * contiguous point, so nothing between is lost.
     */
    private migrate(pos: StreamPos[], p: StreamPos): StreamPos {
        const pin = this.pin!;
        if (!pin.stream.startsWith("b:") || p.gen !== pin.gen || p.line !== pin.next) return p;
        const g = pos.find((q) => q.stream.startsWith("g:"));
        if (!g) return p;
        this.deps.log(`transcript cursor: following ${g.stream} from line ${g.line} (was ${pin.stream})`);
        this.pin = { stream: g.stream, gen: g.gen, next: g.line };
        return g;
    }
}

/** Whether `line` holds text of an ACP agent's reply or thought, which the history pass joins (`transcript/coalesce.rs`). */
function isJoinedReply(line: string | undefined): boolean {
    return !!line && /"sessionUpdate"\s*:\s*"agent_(message|thought)_chunk"/.test(line);
}

/** Most unmatched texts an `EchoLedger` keeps, per side. */
const ECHO_LEDGER_MAX = 64;

/**
 * Pairs the user messages this pane shows (accepted, optimistic nodes) with
 * their transcript records, by text. Only needed when a record's echo event
 * was lost (a socket drop) and the record comes back through a gap read: it
 * must not become a second node. 5b gives the pairing positional ids; until
 * then equal text is the match, which errs toward dropping a record that
 * already has a node with the same text on screen.
 */
/** Where a record sits: its transcript generation and line. */
type RecordPos = { gen: string; line: number };

export class EchoLedger {
    /** Accepted messages whose record hasn't been seen yet, with their row id. */
    private shown: Array<{ text: string; id?: string }> = [];
    /** Echoes seen before their message was accepted, and where they were. */
    private early: Array<{ text: string; record: string; at?: RecordPos }> = [];

    /**
     * `onPlaced`: a message's row (`id`) met its record at a known position,
     * so the row can take the id a reload will give that record
     * (SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13.md §2).
     */
    constructor(private readonly onPlaced?: (id: string, record: string, at: RecordPos) => void) {}

    accepted(text: string, id?: string): void {
        const early = takeFirst(this.early, text);
        if (early) {
            if (id && early.at) this.onPlaced?.(id, early.record, early.at);
            return;
        }
        pushBounded(this.shown, { text, id });
    }

    /** An echo event's records, from line `from.line` when positioned. */
    echoed(records: string, from?: RecordPos): void {
        splitRecords(records).forEach((record, i) => {
            const text = userText(record);
            if (text === null) return;
            const at = from ? { gen: from.gen, line: from.line + i } : undefined;
            const shown = takeFirst(this.shown, text);
            if (!shown) pushBounded(this.early, { text, record, at });
            else if (shown.id && at) this.onPlaced?.(shown.id, record, at);
        });
    }

    /** A gap line: the record of a message already shown? Consumes the match. */
    isOwnEcho(line: string, at?: RecordPos): boolean {
        const text = userText(line);
        const shown = text === null ? undefined : takeFirst(this.shown, text);
        if (!shown) return false;
        if (shown.id && at) this.onPlaced?.(shown.id, line, at);
        return true;
    }
}

/** The text of a stdin user record (`{"type":"user","message":{"content":"…"}}`). */
function userText(line: string): string | null {
    if (!line.includes('"user"')) return null;
    try {
        const rec = JSON.parse(line);
        const content = rec?.type === "user" ? rec.message?.content : undefined;
        return typeof content === "string" ? content : null;
    } catch {
        return null;
    }
}

function takeFirst<T extends { text: string }>(list: T[], text: string): T | undefined {
    const i = list.findIndex((e) => e.text === text);
    return i < 0 ? undefined : list.splice(i, 1)[0];
}

function pushBounded<T>(list: T[], entry: T): void {
    list.push(entry);
    if (list.length > ECHO_LEDGER_MAX) list.shift();
}

export type HistorySettlement = CursorPin | "empty" | null;

/**
 * Carries the history load's outcome to the stream hook: the two hooks mount
 * independently, and either may be first. `settle` keeps the first value;
 * `onSettle` runs its callback at once if the value is already known.
 */
export interface TranscriptSettleLatch {
    settle(outcome: HistorySettlement): void;
    onSettle(cb: (outcome: HistorySettlement) => void): () => void;
}

export function createTranscriptSettleLatch(): TranscriptSettleLatch {
    let settled = false;
    let value: HistorySettlement = null;
    const waiters = new Set<(outcome: HistorySettlement) => void>();
    return {
        settle(outcome) {
            if (settled) return;
            settled = true;
            value = outcome;
            for (const cb of [...waiters]) cb(value);
            waiters.clear();
        },
        onSettle(cb) {
            if (settled) {
                cb(value);
                return () => {};
            }
            waiters.add(cb);
            return () => waiters.delete(cb);
        },
    };
}

/**
 * Where a history read leaves the cursor: the lines it showed end at
 * `min(offset, total) + lines.length`. Only a read that names its stream and
 * generation can say — anything else is `null` (the cursor starts at the
 * first live event).
 */
export function historyPin(
    offset: number,
    resp: { lines?: string[] | null; total?: number; stream?: string; gen?: string } | null | undefined,
): CursorPin | null {
    if (!resp?.stream || !resp.gen) return null;
    const start = typeof resp.total === "number" ? Math.min(offset, resp.total) : offset;
    return { stream: resp.stream, gen: resp.gen, next: start + (resp.lines?.length ?? 0) };
}

function countNewlines(text: string): number {
    let n = 0;
    for (let i = text.indexOf("\n"); i >= 0; i = text.indexOf("\n", i + 1)) n++;
    return n;
}

function decode(data64: string): string {
    return new TextDecoder().decode(base64ToArray(data64));
}

/** Non-blank lines, the rule the backend counts by (`filestore/lines.rs`). */
export function splitRecords(text: string): string[] {
    return text.split("\n").filter((l) => l.trim() !== "");
}
