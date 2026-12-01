// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Names the request behind a slow `Response.json` continuation.
 *
 * The long-frame line (`long-frames.ts`) says that a promise continuation ran for N ms and that `Response.json` made
 * the promise. It cannot say which request was answered: every host command and every service call reads its answer
 * the same way, from the same two functions, so the file and position are the same for all of them, and what is slow
 * is whatever resumed after the answer, not the reading. This is the other half, as `slow-ws-handler` is for a
 * websocket message: the callers that read an answer note what they had asked (`noteJsonAnswer`, one write into a
 * fixed ring), and a long frame whose script is a promise continuation of SLOW_JSON_CONTINUATION_MS or more gets one
 * `[perf] slow-json-continuation` line with the requests answered inside that script's time.
 *
 * A request is named by what was asked (`ipc:<command>`, `service:<Service.Method>`, `browser:<route>`), never by
 * what it carried.
 */

import type { LongFrame, LongFrameScript } from "./long-frames";

/** A promise continuation that ran this long, or longer, is named. */
export const SLOW_JSON_CONTINUATION_MS = 250;
/** The answers remembered: a frame is described within a second or two of its end, and few answers arrive in one. */
export const KEPT_ANSWERS = 64;
/** At most this many lines in a window, so a slow stretch does not make the log pipe part of the problem. */
export const SLOW_JSON_LOG_MAX = 5;
export const SLOW_JSON_LOG_WINDOW_MS = 10_000;
/** The requests one line names; the rest are counted. */
const NAMED_REQUESTS = 4;
/** A frame's times are rounded by the browser: an answer noted this long before its script's start still belongs to it. */
const START_SLACK_MS = 2;
const REQUEST_CHARS = 80;

const times = new Float64Array(KEPT_ANSWERS).fill(Number.NEGATIVE_INFINITY);
const requests: string[] = new Array<string>(KEPT_ANSWERS).fill("");
let next = 0;

/**
 * Called first thing in the continuation that got a fetch's JSON: remembers that `request` was answered now. Cheap
 * enough for every answer (two array writes, no allocation beyond the caller's string).
 */
export function noteJsonAnswer(request: string, at: number = performance.now()): void {
    times[next] = at;
    requests[next] = request;
    next = (next + 1) % KEPT_ANSWERS;
}

/** The requests answered from `from` to `to` (page clock, ms), the earliest first. */
export function answersBetween(from: number, to: number): string[] {
    const found: { at: number; request: string }[] = [];
    for (let i = 0; i < KEPT_ANSWERS; i++) {
        if (times[i] >= from && times[i] <= to) found.push({ at: times[i], request: requests[i] });
    }
    return found.sort((a, b) => a.at - b.at).map((f) => f.request.slice(0, REQUEST_CHARS));
}

/** Test hook: forget every answer. */
export function resetJsonAnswersForTests(): void {
    times.fill(Number.NEGATIVE_INFINITY);
    requests.fill("");
    next = 0;
}

const isPromiseContinuation = (s: LongFrameScript): boolean => s.invokerType === "resolve-promise" || s.invokerType === "reject-promise";
const madeByJson = (s: LongFrameScript): boolean => /Response\.json/.test(s.invoker ?? "");

/** `a, b, b` as `a, b x2`: the same request answered several times in one script reads once. */
function countRuns(names: string[]): string[] {
    const out: { name: string; n: number }[] = [];
    for (const name of names) {
        const last = out[out.length - 1];
        if (last && last.name === name) last.n++;
        else out.push({ name, n: 1 });
    }
    return out.map((r) => (r.n > 1 ? `${r.name} x${r.n}` : r.name));
}

/**
 * The lines for one long frame: one for each promise continuation in it that ran SLOW_JSON_CONTINUATION_MS or more and
 * either answered a noted request or was made by `Response.json`. A continuation of `Response.json` that answered no
 * noted request is still written, as `request=unnamed`, with where it ran: it is one of the callers that note nothing.
 */
export function describeSlowJsonContinuations(frame: LongFrame): string[] {
    const lines: string[] = [];
    for (const script of frame.scripts ?? []) {
        if (script.duration < SLOW_JSON_CONTINUATION_MS || !isPromiseContinuation(script)) continue;
        // Without the script's own start (an older runtime) the frame's span is the best that can be said.
        const start = script.startTime ?? frame.startTime;
        const end = script.startTime != null ? script.startTime + script.duration : frame.startTime + frame.duration;
        const names = countRuns(answersBetween(start - START_SLACK_MS, end));
        if (names.length === 0 && !madeByJson(script)) continue;
        const shown = names.slice(0, NAMED_REQUESTS).join(",");
        const more = names.length > NAMED_REQUESTS ? ` (+${names.length - NAMED_REQUESTS} more)` : "";
        const forced = script.forcedStyleAndLayoutDuration ? ` forced-layout=${Math.round(script.forcedStyleAndLayoutDuration)}ms` : "";
        const where = script.sourceURL ? ` at=${(script.sourceURL.split(/[?#]/)[0].split("/").pop() ?? "").slice(0, 60)}:${script.sourceCharPosition ?? -1}` : "";
        lines.push(
            `slow-json-continuation ${Math.round(script.duration)}ms request=${shown || "unnamed"}${more}${forced} frame=${Math.round(frame.duration)}ms${names.length === 0 ? where : ""}`
        );
    }
    return lines;
}

/** Writes a frame's lines, up to SLOW_JSON_LOG_MAX per SLOW_JSON_LOG_WINDOW_MS; the ones over that are counted into the next. */
export function createSlowJsonLogger(
    log: (line: string) => void = (line) => console.warn(line),
    now: () => number = () => performance.now(),
): (frame: LongFrame) => void {
    let windowStart = Number.NEGATIVE_INFINITY;
    let logged = 0;
    let skipped = 0;
    return (frame) => {
        for (const line of describeSlowJsonContinuations(frame)) {
            const t = now();
            if (t - windowStart > SLOW_JSON_LOG_WINDOW_MS) {
                windowStart = t;
                logged = 0;
            }
            if (logged >= SLOW_JSON_LOG_MAX) {
                skipped++;
                continue;
            }
            logged++;
            const more = skipped > 0 ? ` (+${skipped} slow continuations not logged)` : "";
            skipped = 0;
            log(`[perf] ${line}${more}`);
        }
    };
}
