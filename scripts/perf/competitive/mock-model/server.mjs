// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The local mock model: a small HTTP server on the loopback that answers every request with the same recorded reply, streamed at
// a fixed pace, in the protocol the request used. A product pointed at it spends no tokens and has no network in its timing.
//
//   node scripts/perf/competitive/mock-model/server.mjs [--port 0] [--tokens 8000] [--seconds 60]   (prints one JSON line)
//
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 5.

import http from "node:http";
import { fileURLToPath } from "node:url";
import { encode, estimateTokens, ROUTES } from "./protocols.mjs";
import { chunksOf, pace, replyTokens, W1 } from "./replay.mjs";

const MAX_BODY = 20 * 1024 * 1024;

function readBody(req) {
    return new Promise((resolve, reject) => {
        const parts = [];
        let size = 0;
        req.on("data", (c) => {
            size += c.length;
            if (size > MAX_BODY) {
                reject(Object.assign(new Error("request too large"), { status: 413 }));
                req.destroy();
                return;
            }
            parts.push(c);
        });
        req.on("end", () => resolve(Buffer.concat(parts).toString("utf8")));
        req.on("error", reject);
    });
}

function sendJson(res, status, body) {
    const text = JSON.stringify(body);
    res.writeHead(status, { "content-type": "application/json", "content-length": Buffer.byteLength(text) });
    res.end(text);
}

/**
 * Creates the server (not yet listening). Options: `tokens`, `durationMs`, `eventTokens`, `seed` (the reply and its pace; the
 * defaults are workload W1), `model` (the name it reports), `sleep` and `now` (injectable clock).
 * Returns `{ listen, close, stats, reset }`; `listen()` resolves to `{ url, port }` and binds the loopback only.
 */
export function createMockServer({ tokens = W1.tokens, durationMs = W1.durationMs, eventTokens = W1.eventTokens, seed = 1, model = "mock-model-1", sleep, now = Date.now } = {}) {
    const words = replyTokens({ tokens, seed });
    const chunks = chunksOf(words, eventTokens);
    const text = words.join("");
    const outputTokens = words.length;
    let records = [];
    let active = 0;
    let counter = 0;

    async function play(req, res, route, body) {
        const n = ++counter;
        const inputTokens = estimateTokens(JSON.stringify(body.messages ?? body.input ?? body.prompt ?? ""));
        const stream = typeof body.stream === "boolean" ? body.stream : route.streamDefault;
        const created = Math.floor(now() / 1000);
        let sequence = 0;
        const ctx = { id: `mock_${n}`, model, created, createdAt: new Date(now()).toISOString(), inputTokens, outputTokens, text, includeUsage: Boolean(body.stream_options?.include_usage), seq: () => sequence++ };
        const record = { n, route: route.name, stream, at: now(), inputTokens, completed: false, aborted: false };
        records.push(record);
        if (!stream) {
            sendJson(res, 200, route.protocol.body(ctx));
            record.completed = true;
            return;
        }
        active++;
        res.on("close", () => {
            if (!record.completed) record.aborted = true;
        });
        res.writeHead(200, { "content-type": route.protocol.contentType, "cache-control": "no-cache", connection: "keep-alive" });
        const write = (frames) => {
            for (const f of frames) res.write(encode(f));
        };
        try {
            write(route.protocol.head(ctx));
            for await (const chunk of pace(chunks, { durationMs, sleep, now })) {
                if (res.destroyed || res.writableEnded) return;
                write(route.protocol.delta(chunk, ctx));
            }
            if (res.destroyed) return;
            write(route.protocol.tail(ctx));
            record.completed = true;
            res.end();
        } finally {
            active--;
        }
    }

    const server = http.createServer(async (req, res) => {
        const path = (req.url ?? "/").split("?")[0];
        try {
            if (req.method === "GET" && path === "/health") return sendJson(res, 200, { ok: true });
            if (req.method === "GET" && path === "/v1/models") return sendJson(res, 200, { object: "list", data: [{ id: model, object: "model", type: "model", display_name: model, created: 0, owned_by: "mock" }], has_more: false });
            if (req.method === "GET" && path === "/api/tags") return sendJson(res, 200, { models: [{ name: model, model, size: 0 }] });
            if (req.method === "POST" && path === "/v1/messages/count_tokens") {
                const body = JSON.parse((await readBody(req)) || "{}");
                return sendJson(res, 200, { input_tokens: estimateTokens(JSON.stringify(body.messages ?? "")) });
            }
            const route = ROUTES[`${req.method} ${path}`];
            if (!route) return sendJson(res, 404, { error: { type: "not_found", message: `the mock model has no ${req.method} ${path}` } });
            let body;
            try {
                body = JSON.parse((await readBody(req)) || "{}");
            } catch (e) {
                if (e.status) throw e;
                return sendJson(res, 400, { error: { type: "invalid_request_error", message: "the request body is not JSON" } });
            }
            await play(req, res, route, body);
        } catch (e) {
            if (!res.headersSent) sendJson(res, e.status ?? 500, { error: { type: "mock_error", message: String(e.message ?? e) } });
            else res.destroy();
        }
    });

    return {
        listen: (port = 0) =>
            new Promise((resolve, reject) => {
                server.once("error", reject);
                server.listen(port, "127.0.0.1", () => resolve({ url: `http://127.0.0.1:${server.address().port}`, port: server.address().port }));
            }),
        close: () =>
            new Promise((resolve) => {
                server.close(() => resolve());
                server.closeAllConnections?.();
            }),
        /** What was asked of it: one record per request, and how many streams are open now. */
        stats: () => ({ requests: records.map((r) => ({ ...r })), active }),
        reset: () => {
            records = [];
        },
    };
}

function arg(argv, name, fallback) {
    const i = argv.indexOf(`--${name}`);
    return i >= 0 && argv[i + 1] !== undefined ? Number(argv[i + 1]) : fallback;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
    const argv = process.argv.slice(2);
    const server = createMockServer({ tokens: arg(argv, "tokens", W1.tokens), durationMs: arg(argv, "seconds", W1.durationMs / 1000) * 1000 });
    const { url, port } = await server.listen(arg(argv, "port", 0));
    console.log(JSON.stringify({ url, port }));
    const stop = () => server.close().then(() => process.exit(0));
    process.on("SIGINT", stop);
    process.on("SIGTERM", stop);
}
