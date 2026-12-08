// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it } from "vitest";
import { chunksOf, pace, replyText, replyTokens, W1 } from "./replay.mjs";
import { createMockServer } from "./server.mjs";

describe("the recorded reply", () => {
    it("is the same for the same seed and different for another", () => {
        expect(replyText({ tokens: 200, seed: 3 })).toBe(replyText({ tokens: 200, seed: 3 }));
        expect(replyText({ tokens: 200, seed: 3 })).not.toBe(replyText({ tokens: 200, seed: 4 }));
    });
    it("has the workload's size, in sentences, ending on a full stop", () => {
        const tokens = replyTokens();
        expect(tokens).toHaveLength(W1.tokens);
        expect(tokens.join("").trimEnd().endsWith(".")).toBe(true);
    });
    it("is cut into events that join back to the reply", () => {
        const tokens = replyTokens({ tokens: 101 });
        const chunks = chunksOf(tokens, 8);
        expect(chunks).toHaveLength(13);
        expect(chunks.join("")).toBe(tokens.join(""));
    });
});

describe("pace", () => {
    it("is due at equal steps, the last at the full duration, and does not stretch for a late consumer", async () => {
        let clock = 0;
        const waits = [];
        const sleep = async (ms) => {
            waits.push(ms);
            clock += ms;
        };
        const seen = [];
        for await (const c of pace(["a", "b", "c", "d"], { durationMs: 400, sleep, now: () => clock })) {
            seen.push([c, clock]);
            if (c === "a") clock += 250; // the consumer is slow once: 250 ms late for the second chunk
        }
        expect(seen.map((s) => s[0]).join("")).toBe("abcd");
        expect(seen[0][1]).toBe(100);
        expect(seen[3][1]).toBe(400);
        expect(waits.every((w) => w > 0)).toBe(true);
    });
});

describe("the server", () => {
    let server;
    afterEach(async () => {
        await server?.close();
        server = null;
    });
    const start = async (options = {}) => {
        server = createMockServer({ tokens: 40, durationMs: 0, eventTokens: 8, ...options });
        return (await server.listen(0)).url;
    };
    const post = (url, path, body) => fetch(url + path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
    const expected = replyText({ tokens: 40 });

    it("listens on the loopback only", async () => {
        const url = await start();
        expect(url.startsWith("http://127.0.0.1:")).toBe(true);
        expect(await (await fetch(url + "/health")).json()).toEqual({ ok: true });
    });

    it("answers the Anthropic messages API, streamed and not", async () => {
        const url = await start();
        const whole = await (await post(url, "/v1/messages", { model: "x", max_tokens: 10, messages: [{ role: "user", content: "hi" }] })).json();
        expect(whole.content[0].text).toBe(expected);
        expect(whole.stop_reason).toBe("end_turn");
        const text = await (await post(url, "/v1/messages", { stream: true, messages: [{ role: "user", content: "hi" }] })).text();
        const events = [...text.matchAll(/^event: (.+)$/gm)].map((m) => m[1]);
        expect(events[0]).toBe("message_start");
        expect(events.at(-1)).toBe("message_stop");
        const deltas = [...text.matchAll(/^data: (.+)$/gm)].map((m) => JSON.parse(m[1])).filter((d) => d.type === "content_block_delta");
        expect(deltas.map((d) => d.delta.text).join("")).toBe(expected);
    });

    it("answers OpenAI chat completions, streamed and not", async () => {
        const url = await start();
        const whole = await (await post(url, "/v1/chat/completions", { messages: [{ role: "user", content: "hi" }] })).json();
        expect(whole.choices[0].message.content).toBe(expected);
        const text = await (await post(url, "/v1/chat/completions", { stream: true, stream_options: { include_usage: true }, messages: [] })).text();
        expect(text.trimEnd().endsWith("data: [DONE]")).toBe(true);
        const frames = [...text.matchAll(/^data: (\{.+\})$/gm)].map((m) => JSON.parse(m[1]));
        expect(frames.flatMap((f) => f.choices.map((c) => c.delta?.content ?? "")).join("")).toBe(expected);
        expect(frames.at(-1).usage.completion_tokens).toBe(40);
    });

    it("answers OpenAI responses with numbered events and a completed response", async () => {
        const url = await start();
        const whole = await (await post(url, "/v1/responses", { input: "hi" })).json();
        expect(whole.output[0].content[0].text).toBe(expected);
        const text = await (await post(url, "/v1/responses", { stream: true, input: "hi" })).text();
        const frames = [...text.matchAll(/^data: (\{.+\})$/gm)].map((m) => JSON.parse(m[1]));
        expect(frames.map((f) => f.sequence_number)).toEqual(frames.map((_, i) => i));
        expect(frames.filter((f) => f.type === "response.output_text.delta").map((f) => f.delta).join("")).toBe(expected);
        expect(frames.at(-1).type).toBe("response.completed");
        expect(frames.at(-1).response.output[0].content[0].text).toBe(expected);
    });

    it("answers the local-model chat endpoint, streaming by default", async () => {
        const url = await start();
        const lines = (await (await post(url, "/api/chat", { messages: [{ role: "user", content: "hi" }] })).text()).trim().split("\n").map((l) => JSON.parse(l));
        expect(lines.map((l) => l.message.content).join("")).toBe(expected);
        expect(lines.at(-1)).toMatchObject({ done: true, done_reason: "stop" });
        const whole = await (await post(url, "/api/chat", { stream: false, messages: [] })).json();
        expect(whole.message.content).toBe(expected);
    });

    it("lists its one model and refuses what it does not serve", async () => {
        const url = await start({ model: "m1" });
        expect((await (await fetch(url + "/v1/models")).json()).data[0].id).toBe("m1");
        expect((await fetch(url + "/v1/nothing")).status).toBe(404);
        expect((await fetch(url + "/v1/messages", { method: "POST", body: "{not json" })).status).toBe(400);
    });

    it("records every request, and a stream the client dropped is marked aborted", async () => {
        const url = await start({ tokens: 4000, durationMs: 60_000, sleep: () => new Promise((r) => setTimeout(r, 5)), now: () => Date.now() });
        const done = await (await post(url, "/v1/messages", { messages: [] })).json();
        expect(done.type).toBe("message");
        const ctl = new AbortController();
        const r = await fetch(url + "/v1/chat/completions", { method: "POST", signal: ctl.signal, body: JSON.stringify({ stream: true }) });
        await r.body.getReader().read();
        ctl.abort();
        await new Promise((r) => setTimeout(r, 80));
        const { requests, active } = server.stats();
        expect(requests.map((q) => [q.route, q.completed, q.aborted])).toEqual([["anthropic", true, false], ["openai-chat", false, true]]);
        expect(active).toBe(0);
        server.reset();
        expect(server.stats().requests).toEqual([]);
    });
});
