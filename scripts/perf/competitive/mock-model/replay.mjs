// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The recorded turn the mock model replays, and its pace. Workload W1 of the competitive benchmark: a fixed reply of about
// 8,000 tokens streamed in one minute, text only. Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 5.

/** Workload W1. A "token" here is one word and its space: the count is the number the harness paces, not a tokenizer's. */
export const W1 = Object.freeze({ id: "W1", tokens: 8000, durationMs: 60_000, eventTokens: 8, turns: 5 });

const WORDS = "the a pane agent memory renderer process window terminal buffer scrollback heap layout store reducer event stream turn tool result markdown block frame list node row height measure flush queue scheduler socket backend frontend cache limit budget pressure release retain allocate fragment compact collect".split(" ");

/** The first two and the last two words of the reply, which a terminal run waits for on screen to know the reply began and ended. */
export function replyMarkers(options) {
    const t = replyTokens(options);
    return { first: t.slice(0, 2).join("").trim(), last: t.slice(-2).join("").trim() };
}

/** The same words in the same order for the same seed and count: two products are shown the same reply. */
export function replyTokens({ tokens = W1.tokens, seed = 1 } = {}) {
    let s = seed;
    const rnd = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
    const out = [];
    let sentenceStart = true;
    let sinceStop = 0;
    for (let i = 0; i < tokens; i++) {
        let w = WORDS[Math.floor(rnd() * WORDS.length)];
        if (sentenceStart) w = w[0].toUpperCase() + w.slice(1);
        sinceStop++;
        const stop = sinceStop >= 12 && rnd() < 0.2;
        if (stop || i === tokens - 1) {
            w += ".";
            sinceStop = 0;
        }
        sentenceStart = stop;
        // A paragraph break now and then, so a renderer gets blocks and not one long line.
        out.push(w + (stop && rnd() < 0.25 ? "\n\n" : " "));
    }
    return out;
}

/** The reply cut into stream events of `eventTokens` tokens each: an array of strings. */
export function chunksOf(tokens, eventTokens = W1.eventTokens) {
    const n = Math.max(1, Math.floor(eventTokens));
    const out = [];
    for (let i = 0; i < tokens.length; i += n) out.push(tokens.slice(i, i + n).join(""));
    return out;
}

/** The whole reply as one string. */
export function replyText(options) {
    return replyTokens(options).join("");
}

/**
 * Yields the chunks at a fixed pace: chunk i is due at `start + (i + 1) * durationMs / count`, so the last one ends the reply
 * at `durationMs` and a slow consumer does not stretch the whole (a late chunk is sent at once, the next is on time).
 * `sleep` and `now` are injectable.
 */
export async function* pace(chunks, { durationMs, sleep = (ms) => new Promise((r) => setTimeout(r, ms)), now = Date.now } = {}) {
    const start = now();
    const step = chunks.length ? durationMs / chunks.length : 0;
    for (let i = 0; i < chunks.length; i++) {
        const wait = start + (i + 1) * step - now();
        if (wait > 0) await sleep(wait);
        yield chunks[i];
    }
}
