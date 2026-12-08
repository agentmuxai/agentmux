// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What each model protocol looks like on the wire, for one text-only reply: the Anthropic messages API, the OpenAI chat
// completions and responses APIs, and a local-model (Ollama) chat endpoint. Each encoder returns plain frames; the server
// writes them. A frame is `{ event, data }` (server-sent events) or `{ line }` (one line of newline-delimited JSON), or
// `{ done }` for the OpenAI sentinel.

const MODEL_DEFAULT = "mock-model-1";

/** Rough size of a request in tokens (a quarter of its characters): the usage numbers are an estimate, said so in the README. */
export function estimateTokens(text) {
    return Math.ceil(String(text).length / 4);
}

/** Turns one frame into the bytes written to the socket. */
export function encode(frame) {
    if ("done" in frame) return "data: [DONE]\n\n";
    if ("line" in frame) return JSON.stringify(frame.line) + "\n";
    return (frame.event ? `event: ${frame.event}\n` : "") + `data: ${JSON.stringify(frame.data)}\n\n`;
}

export const anthropic = {
    contentType: "text/event-stream",
    head({ id, model = MODEL_DEFAULT, inputTokens = 0 }) {
        return [
            { event: "message_start", data: { type: "message_start", message: { id, type: "message", role: "assistant", model, content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: inputTokens, output_tokens: 0 } } } },
            { event: "content_block_start", data: { type: "content_block_start", index: 0, content_block: { type: "text", text: "" } } },
            { event: "ping", data: { type: "ping" } },
        ];
    },
    delta(text) {
        return [{ event: "content_block_delta", data: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text } } }];
    },
    tail({ outputTokens = 0 }) {
        return [
            { event: "content_block_stop", data: { type: "content_block_stop", index: 0 } },
            { event: "message_delta", data: { type: "message_delta", delta: { stop_reason: "end_turn", stop_sequence: null }, usage: { output_tokens: outputTokens } } },
            { event: "message_stop", data: { type: "message_stop" } },
        ];
    },
    body({ id, model = MODEL_DEFAULT, inputTokens = 0, outputTokens = 0, text }) {
        return { id, type: "message", role: "assistant", model, content: [{ type: "text", text }], stop_reason: "end_turn", stop_sequence: null, usage: { input_tokens: inputTokens, output_tokens: outputTokens } };
    },
};

export const openaiChat = {
    contentType: "text/event-stream",
    head({ id, model = MODEL_DEFAULT, created }) {
        return [{ data: { id, object: "chat.completion.chunk", created, model, choices: [{ index: 0, delta: { role: "assistant", content: "" }, finish_reason: null }] } }];
    },
    delta(text, { id, model = MODEL_DEFAULT, created }) {
        return [{ data: { id, object: "chat.completion.chunk", created, model, choices: [{ index: 0, delta: { content: text }, finish_reason: null }] } }];
    },
    tail({ id, model = MODEL_DEFAULT, created, inputTokens = 0, outputTokens = 0, includeUsage = false }) {
        const frames = [{ data: { id, object: "chat.completion.chunk", created, model, choices: [{ index: 0, delta: {}, finish_reason: "stop" }] } }];
        if (includeUsage) frames.push({ data: { id, object: "chat.completion.chunk", created, model, choices: [], usage: { prompt_tokens: inputTokens, completion_tokens: outputTokens, total_tokens: inputTokens + outputTokens } } });
        frames.push({ done: true });
        return frames;
    },
    body({ id, model = MODEL_DEFAULT, created, inputTokens = 0, outputTokens = 0, text }) {
        return { id, object: "chat.completion", created, model, choices: [{ index: 0, message: { role: "assistant", content: text }, finish_reason: "stop" }], usage: { prompt_tokens: inputTokens, completion_tokens: outputTokens, total_tokens: inputTokens + outputTokens } };
    },
};

export const openaiResponses = {
    contentType: "text/event-stream",
    // The responses stream numbers its events; the server passes a counter through `ctx.seq`.
    head(ctx) {
        const { id, model = MODEL_DEFAULT, created } = ctx;
        const item = { id: `${id}_msg`, type: "message", role: "assistant", status: "in_progress", content: [] };
        const base = { id, object: "response", created_at: created, model, status: "in_progress", output: [] };
        return [
            { event: "response.created", data: { type: "response.created", sequence_number: ctx.seq(), response: base } },
            { event: "response.in_progress", data: { type: "response.in_progress", sequence_number: ctx.seq(), response: base } },
            { event: "response.output_item.added", data: { type: "response.output_item.added", sequence_number: ctx.seq(), output_index: 0, item } },
            { event: "response.content_part.added", data: { type: "response.content_part.added", sequence_number: ctx.seq(), item_id: item.id, output_index: 0, content_index: 0, part: { type: "output_text", text: "", annotations: [] } } },
        ];
    },
    delta(text, ctx) {
        return [{ event: "response.output_text.delta", data: { type: "response.output_text.delta", sequence_number: ctx.seq(), item_id: `${ctx.id}_msg`, output_index: 0, content_index: 0, delta: text } }];
    },
    tail(ctx) {
        const { id, model = MODEL_DEFAULT, created, inputTokens = 0, outputTokens = 0, text = "" } = ctx;
        const itemId = `${id}_msg`;
        const part = { type: "output_text", text, annotations: [] };
        const item = { id: itemId, type: "message", role: "assistant", status: "completed", content: [part] };
        return [
            { event: "response.output_text.done", data: { type: "response.output_text.done", sequence_number: ctx.seq(), item_id: itemId, output_index: 0, content_index: 0, text } },
            { event: "response.content_part.done", data: { type: "response.content_part.done", sequence_number: ctx.seq(), item_id: itemId, output_index: 0, content_index: 0, part } },
            { event: "response.output_item.done", data: { type: "response.output_item.done", sequence_number: ctx.seq(), output_index: 0, item } },
            { event: "response.completed", data: { type: "response.completed", sequence_number: ctx.seq(), response: { id, object: "response", created_at: created, model, status: "completed", output: [item], usage: { input_tokens: inputTokens, output_tokens: outputTokens, total_tokens: inputTokens + outputTokens } } } },
        ];
    },
    body({ id, model = MODEL_DEFAULT, created, inputTokens = 0, outputTokens = 0, text }) {
        const item = { id: `${id}_msg`, type: "message", role: "assistant", status: "completed", content: [{ type: "output_text", text, annotations: [] }] };
        return { id, object: "response", created_at: created, model, status: "completed", output: [item], usage: { input_tokens: inputTokens, output_tokens: outputTokens, total_tokens: inputTokens + outputTokens } };
    },
};

export const ollamaChat = {
    contentType: "application/x-ndjson",
    head() {
        return [];
    },
    delta(text, { model = MODEL_DEFAULT, createdAt }) {
        return [{ line: { model, created_at: createdAt, message: { role: "assistant", content: text }, done: false } }];
    },
    tail({ model = MODEL_DEFAULT, createdAt, inputTokens = 0, outputTokens = 0 }) {
        return [{ line: { model, created_at: createdAt, message: { role: "assistant", content: "" }, done: true, done_reason: "stop", prompt_eval_count: inputTokens, eval_count: outputTokens } }];
    },
    body({ model = MODEL_DEFAULT, createdAt, inputTokens = 0, outputTokens = 0, text }) {
        return { model, created_at: createdAt, message: { role: "assistant", content: text }, done: true, done_reason: "stop", prompt_eval_count: inputTokens, eval_count: outputTokens };
    },
};

/** Route table: method and path → protocol and whether the request streams when it does not say. */
export const ROUTES = {
    "POST /v1/messages": { name: "anthropic", protocol: anthropic, streamDefault: false },
    "POST /v1/chat/completions": { name: "openai-chat", protocol: openaiChat, streamDefault: false },
    "POST /v1/responses": { name: "openai-responses", protocol: openaiResponses, streamDefault: false },
    // Ollama's chat endpoint streams unless told not to.
    "POST /api/chat": { name: "local-chat", protocol: ollamaChat, streamDefault: true },
};
