// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Names the websocket message whose handling took long, so a stretch like the 28 s `DOMWebSocket.onmessage` frame of
 * 2026-11-15 says which message it was. The long-frame line (`perf/long-frames.ts`) has the listener and its time and
 * nothing about the message; this line is the other half: one `[perf] slow-ws-handler` per message that took
 * SLOW_WS_HANDLER_MS or more, with its kind, size and block.
 *
 * Two times: `sync` is the listener itself (parse, router, the handlers it called, and the store writes whose effects Solid
 * ran at once); `total` also covers every promise continuation that ran after it in the same task, however many
 * generations deep (an awaited RPC response resumes through an async generator and then the caller's own awaits), which
 * Chromium counts in the same frame. A message whose `total` is far over its `sync` is slow in what resumed after it,
 * not in what it carried.
 *
 * `total` is read in a task of its own, queued behind the listener: that task runs only once the microtask queue is
 * empty. (A check queued as a microtask sees the first generation only: slowness in the second or a later one went
 * unnamed, as in a 3.4 s `DOMWebSocket.onmessage` frame at window start whose message had no line.) The reading is
 * cut at the start of the next message, so a message is never charged with another one's time.
 */

/** A message handled in this long, or longer, is logged. */
export const SLOW_WS_HANDLER_MS = 40;
/** At most this many lines in a window, so a stretch of slow messages does not make the log pipe part of the problem. */
export const SLOW_WS_LOG_MAX = 20;
export const SLOW_WS_LOG_WINDOW_MS = 10_000;

interface WireMessage {
    eventtype?: unknown;
    data?: unknown;
}

const scopeBlock = (scopes: unknown): string | null => {
    if (!Array.isArray(scopes)) return null;
    const found = scopes.find((s) => typeof s === "string" && s.startsWith("block:"));
    return typeof found === "string" ? found.slice(0, 40) : null;
};

/**
 * What a message is, in a few words and without its content: `kind` (an event by name, an RPC request by command, an RPC
 * response by its id), the block an event is scoped to, the number of items an event carries when it is a list, and the
 * message's size in characters.
 */
export function describeWsMessage(msg: unknown, size: number, command?: string): string {
    const parts: string[] = [];
    const wire = (msg ?? {}) as WireMessage;
    const rpc = (wire.data ?? {}) as Record<string, unknown>;
    if (typeof wire.eventtype === "string" && wire.eventtype !== "rpc") parts.push(`type=${wire.eventtype.slice(0, 40)}`);
    if (rpc.command === "eventrecv") {
        const ev = (rpc.data ?? {}) as Record<string, unknown>;
        parts.push(`kind=event:${typeof ev.event === "string" ? ev.event.slice(0, 60) : "?"}`);
        const block = scopeBlock(ev.scopes);
        if (block) parts.push(`block=${block}`);
        if (Array.isArray(ev.data)) parts.push(`items=${ev.data.length}`);
        else if (Array.isArray((ev.data as { updates?: unknown } | null)?.updates)) {
            parts.push(`items=${((ev.data as { updates: unknown[] }).updates).length}`);
        }
    } else if (typeof rpc.command === "string") {
        parts.push(`kind=rpc:${rpc.command.slice(0, 60)}`);
        if (typeof rpc.reqid === "string") parts.push(`reqid=${rpc.reqid.slice(0, 12)}`);
    } else if (typeof rpc.resid === "string") {
        parts.push(`kind=rpc-response resid=${rpc.resid.slice(0, 12)}`);
        if (command) parts.push(`cmd=${command.slice(0, 60)}`);
        if (rpc.cont === true) parts.push("cont");
        if (typeof rpc.error === "string") parts.push("error");
    } else {
        parts.push("kind=unknown");
    }
    parts.push(`size=${size}`);
    return parts.join(" ");
}

/** A subscriber that ran this long, or longer, inside one message's dispatch is the one a slow line names. */
export const SLOW_LISTENER_MS = 50;
/** How much of a subscriber's source the line carries: enough to find it, never data. */
const LISTENER_SOURCE_CHARS = 100;

interface SlowListener {
    ms: number;
    event: string;
    scope: string;
    source: string;
}

let slowestListener: SlowListener | null = null;

/** The start of a function's source on one line (a subscriber has no name, its code is how it is found). */
function describeListener(fn: unknown): string {
    if (typeof fn !== "function") return "?";
    return Function.prototype.toString.call(fn).replace(/\s+/g, " ").slice(0, LISTENER_SOURCE_CHARS);
}

/**
 * Called by the event dispatch after each subscriber ran: keeps the slowest one of the message being handled. Nothing is
 * described until a subscriber is over SLOW_LISTENER_MS, so the usual message costs a comparison.
 */
export function noteListenerTime(ms: number, event: string, scope: string | undefined, fn: unknown): void {
    if (ms < SLOW_LISTENER_MS || (slowestListener != null && slowestListener.ms >= ms)) return;
    slowestListener = { ms, event: event.slice(0, 60), scope: (scope ?? "").slice(0, 40), source: describeListener(fn) };
}

/** The slowest subscriber of the message just handled, as the end of its line; clears it for the next message. */
function takeSlowestListener(): string {
    const s = slowestListener;
    slowestListener = null;
    if (s == null) return "";
    return ` slowest-listener=${Math.round(s.ms)}ms event=${s.event}${s.scope ? ` scope=${s.scope}` : ""} source=${JSON.stringify(s.source)}`;
}

/**
 * The command each open RPC request was sent with, by request id, so a response (which carries only the id) can say which
 * call it answers. Filled when a request is sent and emptied when its response generator ends.
 */
const openCommands = new Map<string, string>();

export function noteOpenRpc(reqid: string, command: string): void {
    openCommands.set(reqid, command);
}

export function noteClosedRpc(reqid: string): void {
    openCommands.delete(reqid);
}

/** The command a response answers, read before the message is handled (the request is forgotten once it has resolved). */
export function commandForResponse(msg: unknown): string | undefined {
    const resid = ((msg as WireMessage | null)?.data as { resid?: unknown } | undefined)?.resid;
    return typeof resid === "string" ? openCommands.get(resid) : undefined;
}

interface Clock {
    now: () => number;
    /** Runs `fn` in a task of its own: after the microtasks queued so far, and the ones they queue, are all done. */
    afterTask: (fn: () => void) => void;
    log: (line: string) => void;
}

const taskQueue: (() => void)[] = [];
let taskChannel: MessageChannel | null = null;

/** A task queued behind what is running now: a message-channel post runs before timers and is not clamped to 4 ms. */
function postTask(fn: () => void): void {
    if (typeof MessageChannel === "undefined") {
        setTimeout(fn, 0);
        return;
    }
    if (taskChannel == null) {
        taskChannel = new MessageChannel();
        taskChannel.port1.onmessage = () => taskQueue.splice(0).forEach((f) => f());
    }
    taskQueue.push(fn);
    taskChannel.port2.postMessage(null);
}

const realClock: Clock = {
    now: () => performance.now(),
    afterTask: postTask,
    log: (line) => console.warn(line),
};

interface HandledMessage {
    start: number;
    syncMs: number;
    parseMs: number;
    msg: unknown;
    size: number;
    command?: string;
    listener: string;
}

/** What the caller knows about a message that the message itself does not say. */
export interface HandledExtras {
    /** How long `JSON.parse` of the frame took: it runs before the message can be named. */
    parseMs?: number;
    /** The command a response answers (`commandForResponse`, read before handling). */
    command?: string;
}

/** A parse that took this long, or longer, is on the line. */
const PARSE_NOTE_MS = 5;

/**
 * Wraps the handling of one message: `watch(start, msg, size)` is called with the time the listener began and, once
 * the listener and everything that resumed after it in the same task is done, logs the message if it took long.
 * Rate-limited.
 */
export function createSlowHandlerWatch(clock: Clock = realClock) {
    let windowStart = Number.NEGATIVE_INFINITY;
    let logged = 0;
    let skipped = 0;
    let pending: HandledMessage | null = null;
    let taskQueued = false;

    const settle = (h: HandledMessage, end: number) => {
        const total = Math.max(h.syncMs, end - h.start);
        if (total < SLOW_WS_HANDLER_MS) return;
        const t = clock.now();
        if (t - windowStart > SLOW_WS_LOG_WINDOW_MS) {
            windowStart = t;
            logged = 0;
        }
        if (logged >= SLOW_WS_LOG_MAX) {
            skipped++;
            return;
        }
        logged++;
        const more = skipped > 0 ? ` (+${skipped} slow messages not logged)` : "";
        skipped = 0;
        const parse = h.parseMs >= PARSE_NOTE_MS ? ` parse=${Math.round(h.parseMs)}ms` : "";
        clock.log(
            `[perf] slow-ws-handler total=${Math.round(total)}ms sync=${Math.round(h.syncMs)}ms${parse} ${describeWsMessage(h.msg, h.size, h.command)}${h.listener}${more}`
        );
    };

    return function done(start: number, msg: unknown, size: number, extras: HandledExtras = {}): void {
        const syncMs = clock.now() - start;
        const listener = takeSlowestListener();
        // The previous message's task ended no later than this one began.
        if (pending != null) settle(pending, start);
        pending = { start, syncMs, parseMs: extras.parseMs ?? 0, msg, size, command: extras.command, listener };
        if (taskQueued) return;
        taskQueued = true;
        clock.afterTask(() => {
            taskQueued = false;
            const h = pending;
            pending = null;
            if (h != null) settle(h, clock.now());
        });
    };
}
