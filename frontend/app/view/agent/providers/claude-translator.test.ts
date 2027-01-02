// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";
import { ClaudeTranslator } from "./claude-translator";

describe("ClaudeTranslator", () => {
    // ── A message the user sent from a paired device ────────────────────────
    describe("user message sent from a paired device", () => {
        it("carries the device from the record's amx, and nothing else does", () => {
            const t = new ClaudeTranslator();
            const message = { role: "user", content: "Run the tests again" };
            const [sent] = t.translate({ type: "user", message, amx: { via: "viewer", device: "Pixel 9", message_id: "m1" } });
            expect(sent).toMatchObject({ type: "user_message", message: "Run the tests again", fromDevice: "Pixel 9" });
            const [typed] = t.translate({ type: "user", message });
            expect(typed).not.toHaveProperty("fromDevice");
            const [odd] = t.translate({ type: "user", message, amx: { via: "swarm", device: "Pixel 9" } });
            expect(odd).not.toHaveProperty("fromDevice");
        });
    });

    // ── User messages sent with images ───────────────────────────────────────

    describe("user message with image blocks", () => {
        it("becomes a user_message with the text, not the base64", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "user",
                message: {
                    role: "user",
                    content: [
                        { type: "image", source: { type: "base64", media_type: "image/png", data: "AAAA" } },
                        { type: "text", text: "what's wrong here?" },
                    ],
                },
            });
            expect(events).toHaveLength(1);
            expect(events[0]).toMatchObject({ type: "user_message", message: "what's wrong here?" });
        });

        it("still ignores a text-only array (e.g. the interrupted marker)", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "user",
                message: { role: "user", content: [{ type: "text", text: "[Request interrupted by user]" }] },
            });
            expect(events.filter((e) => e.type === "user_message")).toHaveLength(0);
        });
    });

    // ── Partial assistant dedup ──────────────────────────────────────────────

    describe("partial assistant dedup", () => {
        it("skips partial:true assistant events entirely", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: { content: [{ type: "text", text: "hello world" }] },
                partial: true,
            });
            expect(events).toHaveLength(0);
        });

        it("draws a final assistant line's text when no fragments of it arrived", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: { content: [{ type: "text", text: "hello world" }] },
            });
            expect(events.map((e) => e.type)).toEqual(["text", "session_end"]);
            expect((events[0] as { content: string }).content).toBe("hello world");
        });

        it("skips a final line's text when its fragments already drew it", () => {
            const t = new ClaudeTranslator();
            t.translate({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "text_delta", text: "hello world" } } });
            const events = t.translate({
                type: "assistant",
                message: { content: [{ type: "text", text: "hello world" }] },
            });
            // No text again; the turn ends at the stop reason, which is still to come.
            expect(events).toEqual([]);
            const delta = { type: "message_delta", delta: { stop_reason: "end_turn" } };
            expect(t.translate({ type: "stream_event", event: delta }).map((e) => e.type)).toEqual(["session_end"]);
        });

        describe("a live feed that carries only complete lines", () => {
            it("draws thinking (empty signature), text and the tool call of one reply", () => {
                const t = new ClaudeTranslator();
                const events = t.translate({
                    type: "assistant",
                    message: {
                        id: "msg_live",
                        role: "assistant",
                        content: [
                            { type: "thinking", thinking: "let me look", signature: "" },
                            { type: "text", text: "Checking the file." },
                            { type: "tool_use", id: "toolu_1", name: "Read", input: { file_path: "/a" } },
                        ],
                    },
                });
                expect(events.map((e) => e.type)).toEqual(["thinking", "text", "tool_call"]);
                expect((events[0] as { content: string }).content).toBe("let me look");
                expect((events[1] as { content: string }).content).toBe("Checking the file.");
            });

            it("draws the text when only the thinking arrived as fragments", () => {
                const t = new ClaudeTranslator();
                t.translate({ type: "stream_event", event: { type: "message_start", message: { id: "msg_a", role: "assistant", content: [] } } });
                t.translate({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "thinking_delta", thinking: "hmm" } } });
                const events = t.translate({
                    type: "assistant",
                    message: { id: "msg_a", content: [{ type: "thinking", thinking: "hmm" }, { type: "text", text: "Done." }] },
                });
                expect(events.map((e) => e.type)).toEqual(["text", "session_end"]);
            });

            it("does not draw a reply twice when it arrives as fragments and then as the complete line", () => {
                const t = new ClaudeTranslator();
                t.translate({ type: "stream_event", event: { type: "message_start", message: { id: "msg_b", role: "assistant", content: [] } } });
                t.translate({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "thinking_delta", thinking: "hmm" } } });
                t.translate({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "text_delta", text: "Done." } } });
                const events = t.translate({
                    type: "assistant",
                    message: { id: "msg_b", content: [{ type: "thinking", thinking: "hmm" }, { type: "text", text: "Done." }] },
                });
                expect(events).toEqual([]);
            });

            it("warns, and draws nothing, for a text block with no text", () => {
                const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
                try {
                    const events = new ClaudeTranslator().translate({
                        type: "assistant",
                        message: { id: "msg_c", content: [{ type: "text" }, { type: "tool_use", id: "t", name: "Read", input: {} }] },
                    });
                    expect(events.map((e) => e.type)).toEqual(["tool_call"]);
                    expect(warn).toHaveBeenCalledTimes(1);
                } finally {
                    warn.mockRestore();
                }
            });
        });

        describe("a replay of a stored conversation", () => {
            const reply = (id: string, extra: object = {}) => ({
                type: "assistant",
                message: { id, role: "assistant", content: [{ type: "text", text: "Go ahead." }] },
                ...extra,
            });

            it("draws a finished reply from its complete line when the store kept no fragments", () => {
                const events = new ClaudeTranslator({ replay: true }).translate(reply("msg_1"));
                expect(events.map((e) => e.type)).toEqual(["text", "session_end"]);
                expect((events[0] as { content: string }).content).toBe("Go ahead.");
            });

            it("does not draw it twice when its fragments were replayed", () => {
                const t = new ClaudeTranslator({ replay: true });
                t.translate({ type: "stream_event", event: { type: "message_start", message: { id: "msg_1", role: "assistant", content: [] } } });
                const streamed = t.translate({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "text_delta", text: "Go ahead." } } });
                expect(streamed.map((e) => e.type)).toEqual(["text"]);
                expect(t.translate(reply("msg_1"))).toEqual([]);
                // The next message has no fragments, so it is drawn.
                expect(t.translate(reply("msg_2")).map((e) => e.type)).toEqual(["text", "session_end"]);
            });

            it("does not let fragments of an interrupted reply hide the next turn's reply", () => {
                const t = new ClaudeTranslator({ replay: true });
                t.translate({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "text_delta", text: "half a rep" } } });
                t.translate({ type: "result", subtype: "error_during_execution", is_error: true, result: "cut off" });
                t.translate({ type: "user", message: { role: "user", content: "next question" } });
                expect(t.translate(reply("msg_9")).map((e) => e.type)).toEqual(["text", "session_end"]);
            });

            it("leaves a subagent's reply out of the main thread, and does not end the turn on it", () => {
                expect(new ClaudeTranslator({ replay: true }).translate(reply("msg_1", { parent_tool_use_id: "toolu_1" }))).toEqual([]);
                // A background helper that ends while the parent is in a tool call must not end the parent's turn.
                expect(new ClaudeTranslator().translate(reply("msg_1", { parent_tool_use_id: "toolu_1" }))).toEqual([]);
                expect(new ClaudeTranslator().translate(reply("msg_1")).map((e) => e.type)).toEqual(["text", "session_end"]);
            });
        });

        it("does NOT end the turn on a thinking-only message", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: { content: [{ type: "thinking", thinking: "let me think..." }] },
            });
            // Thinking-only has no tool_use AND no real text — a transitional
            // message, not a real final answer. The thinking is drawn, but
            // session_end must NOT fire here
            // (SPEC_PERSISTENT_TURN_END_TEXT_GATE_2026_07_30.md).
            expect(events.map((e) => e.type)).toEqual(["thinking"]);
        });

        it("does NOT end the turn on whitespace-only text", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: { content: [{ type: "text", text: "   " }] },
            });
            expect(events.some((e) => e.type === "session_end")).toBe(false);
        });

        it("does NOT end the turn on a text-only frame stamped stop_reason 'tool_use' (mid-turn narration)", () => {
            // 2026-08-08 recurrence: the CLI emits one assistant frame PER
            // content block, so narration text before a tool call arrives as
            // its own text-only frame — with the API message's stop_reason
            // ("tool_use") stamped on it. That frame must not settle the UI
            // to "Worked": the tool call from the same message is still
            // coming in the next frame. 377 of 409 text-only frames in a
            // real captured session were this kind.
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: {
                    content: [{ type: "text", text: "Now let me check the config file." }],
                    stop_reason: "tool_use",
                },
            });
            expect(events.map((e) => e.type)).toEqual(["text"]);
        });

        it("ends the turn on a text-only frame stamped stop_reason 'end_turn' (genuine final)", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: {
                    content: [{ type: "text", text: "All done — the fix is merged." }],
                    stop_reason: "end_turn",
                },
            });
            expect(events.map((e) => e.type)).toEqual(["text", "session_end"]);
        });

        it("ends the turn on a text-only frame with NO stop_reason (older CLI compat — cannot reintroduce #1757 stuck-forever)", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: { content: [{ type: "text", text: "Done." }] },
            });
            expect(events.map((e) => e.type)).toEqual(["text", "session_end"]);
        });

        it("ends the turn on stop_reason 'stop_sequence' (terminal, just not end_turn)", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: {
                    content: [{ type: "text", text: "output" }],
                    stop_reason: "stop_sequence",
                },
            });
            expect(events.map((e) => e.type)).toEqual(["text", "session_end"]);
        });

        it("does NOT emit session_end when tool_use is accompanied by text in the same message", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: {
                    content: [
                        { type: "text", text: "Let me check that file." },
                        { type: "tool_use", id: "tool_xyz", name: "Read", input: { file_path: "/foo.txt" } },
                    ],
                },
            });
            expect(events.map((e) => e.type)).toEqual(["text", "tool_call"]);
        });

        it("preserves tool_use blocks in final assistant event", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: {
                    content: [{
                        type: "tool_use",
                        id: "tool_abc",
                        name: "Read",
                        input: { file_path: "/foo.txt" },
                    }],
                },
            });
            expect(events).toHaveLength(1);
            expect(events[0].type).toBe("tool_call");
            expect((events[0] as any).tool).toBe("Read");
            expect((events[0] as any).id).toBe("tool_abc");
            expect((events[0] as any).params).toEqual({ file_path: "/foo.txt" });
        });

        it("full streaming sequence: deltas produce text, assistant event produces nothing", () => {
            const t = new ClaudeTranslator();
            const allEvents: any[] = [];

            // 1. Streaming deltas (via stream_event wrapper)
            allEvents.push(...t.translate({
                type: "stream_event",
                event: { type: "content_block_delta", delta: { type: "text_delta", text: "Hello" } },
            }));
            allEvents.push(...t.translate({
                type: "stream_event",
                event: { type: "content_block_delta", delta: { type: "text_delta", text: " world" } },
            }));

            // 2. Partial assistant snapshot — should be skipped
            allEvents.push(...t.translate({
                type: "assistant",
                message: { content: [{ type: "text", text: "Hello world" }] },
                partial: true,
            }));

            // 3. Final assistant event — text should be skipped (already streamed)
            allEvents.push(...t.translate({
                type: "assistant",
                message: { content: [{ type: "text", text: "Hello world" }] },
            }));

            // Only the two text deltas should produce events
            const textEvents = allEvents.filter((e) => e.type === "text");
            expect(textEvents).toHaveLength(2);
            expect(textEvents[0].content).toBe("Hello");
            expect(textEvents[1].content).toBe(" world");
        });
    });

    // ── stream_event (Anthropic API format) ─────────────────────────────────

    describe("stream_event translation", () => {
        it("translates text_delta to text event", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "stream_event",
                event: { type: "content_block_delta", delta: { type: "text_delta", text: "hi" } },
            });
            expect(events).toEqual([{ type: "text", content: "hi" }]);
        });

        it("translates thinking_delta to thinking event", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "stream_event",
                event: { type: "content_block_delta", delta: { type: "thinking_delta", thinking: "hmm" } },
            });
            expect(events).toEqual([{ type: "thinking", content: "hmm" }]);
        });

        it("translates content_block_start tool_use to tool_call event", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "stream_event",
                event: {
                    type: "content_block_start",
                    content_block: { type: "tool_use", id: "t1", name: "Bash" },
                },
            });
            expect(events).toHaveLength(1);
            expect(events[0].type).toBe("tool_call");
            expect((events[0] as any).id).toBe("t1");
            expect((events[0] as any).tool).toBe("Bash");
        });

        it("accumulates input_json_delta and emits on content_block_stop", () => {
            const t = new ClaudeTranslator();

            // Start tool
            t.translate({
                type: "stream_event",
                event: {
                    type: "content_block_start",
                    content_block: { type: "tool_use", id: "t2", name: "Read" },
                },
            });

            // Accumulate JSON
            t.translate({
                type: "stream_event",
                event: { type: "content_block_delta", delta: { type: "input_json_delta", partial_json: '{"file' } },
            });
            t.translate({
                type: "stream_event",
                event: { type: "content_block_delta", delta: { type: "input_json_delta", partial_json: '_path":"/x"}' } },
            });

            // Stop — should emit tool_call with parsed params
            const events = t.translate({
                type: "stream_event",
                event: { type: "content_block_stop" },
            });
            expect(events).toHaveLength(1);
            expect(events[0].type).toBe("tool_call");
            expect((events[0] as any).params).toEqual({ file_path: "/x" });
        });

        it("discards message_delta and message_stop", () => {
            const t = new ClaudeTranslator();
            expect(t.translate({ type: "stream_event", event: { type: "message_delta" } })).toHaveLength(0);
            expect(t.translate({ type: "stream_event", event: { type: "message_stop" } })).toHaveLength(0);
        });
    });

    // ── Tool result (user message) ──────────────────────────────────────────

    describe("tool_result handling", () => {
        it("translates user message with tool_result blocks", () => {
            const t = new ClaudeTranslator();

            // First register the tool name via a tool_use
            t.translate({
                type: "stream_event",
                event: {
                    type: "content_block_start",
                    content_block: { type: "tool_use", id: "t3", name: "Bash" },
                },
            });

            // Now receive the result
            const events = t.translate({
                type: "user",
                message: {
                    content: [{
                        type: "tool_result",
                        tool_use_id: "t3",
                        content: "command output here",
                        is_error: false,
                    }],
                },
            });
            expect(events).toHaveLength(1);
            expect(events[0].type).toBe("tool_result");
            expect((events[0] as any).tool).toBe("Bash");
            expect((events[0] as any).status).toBe("success");
        });

        // SPEC_TOOL_PREVIEW_CONTENT_FIRST_2026_09_26.md §3.6 — MCP and Agent
        // results arrive as [{type:"text", text}] blocks. Passed through raw,
        // they rendered as a `type | text` table (MCP) or `0: {2 keys}` (Agent).
        const resultOf = (content: unknown) => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "user",
                message: { content: [{ type: "tool_result", tool_use_id: "tb", content, is_error: false }] },
            });
            return (events[0] as any).result;
        };

        it("joins an all-text content-block array into {content}", () => {
            expect(resultOf([{ type: "text", text: "first" }, { type: "text", text: "second" }])).toEqual({
                content: "first\n\nsecond",
            });
            expect(resultOf([{ type: "text", text: "only" }])).toEqual({ content: "only" });
        });

        it("keeps an image array as its text and images; passes any other non-text block through unchanged", () => {
            const withImage = [
                { type: "text", text: "caption" },
                { type: "image", source: { type: "base64", media_type: "image/png", data: "x" } },
            ];
            // Rendered as the image (ResultImages), not `0: {2 keys}`.
            expect(resultOf(withImage)).toEqual({ content: "caption", images: [{ mediaType: "image/png", data: "x" }] });
            const refs = [{ type: "tool_reference", tool_name: "mcp__agentmux__WhoAmI" }];
            expect(resultOf(refs)).toEqual(refs);
        });

        it("marks error tool_results as failed", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "user",
                message: {
                    content: [{
                        type: "tool_result",
                        tool_use_id: "t4",
                        content: "permission denied",
                        is_error: true,
                    }],
                },
            });
            expect(events).toHaveLength(1);
            expect((events[0] as any).status).toBe("failed");
        });
    });

    // ── Result event ────────────────────────────────────────────────────────

    describe("result event", () => {
        it("translates result to session_end with stats", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                cost_usd: 0.042,
                duration_ms: 5000,
                num_turns: 3,
            });
            expect(events).toHaveLength(1);
            expect(events[0].type).toBe("session_end");
            expect((events[0] as any).stats).toEqual({
                cost_usd: 0.042,
                duration_ms: 5000,
                num_turns: 3,
            });
        });

        it("carries token usage — input sums uncached + cache_creation + cache_read, and preserves the split", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                duration_ms: 1000,
                usage: {
                    input_tokens: 2,
                    cache_creation_input_tokens: 49164,
                    cache_read_input_tokens: 20685,
                    output_tokens: 512,
                },
            });
            // input_tokens stays the combined total (back-compat for existing
            // consumers); fresh/cache_creation/cache_read carry the split
            // that was previously discarded — see
            // docs/reports/REPORT_TOKEN_ACCOUNTING_AND_COMPACTION_CONTROL_2026_08_18.md §5.2.
            expect((events[0] as any).stats).toEqual({
                duration_ms: 1000,
                input_tokens: 2 + 49164 + 20685,
                output_tokens: 512,
                fresh_input_tokens: 2,
                cache_creation_input_tokens: 49164,
                cache_read_input_tokens: 20685,
            });
        });

        it("omits token fields when usage is absent or all-zero", () => {
            const t = new ClaudeTranslator();
            expect((t.translate({ type: "result", num_turns: 1 })[0] as any).stats).toEqual({
                num_turns: 1,
            });
            expect(
                (t.translate({ type: "result", usage: { input_tokens: 0, output_tokens: 0 } })[0] as any).stats,
            ).toEqual({});
        });

        it("emits error_result then session_end when is_error:true + api_error_status", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                is_error: true,
                api_error_status: 401,
                result: "Failed to authenticate. API Error: 401 Invalid authentication credentials",
                cost_usd: 0,
            });
            expect(events).toHaveLength(2);
            expect(events[0].type).toBe("error_result");
            expect((events[0] as any).code).toBe(401);
            expect((events[0] as any).message).toContain("401");
            expect(events[1].type).toBe("session_end");
            expect((events[1] as any).failed).toBe(true);
        });

        it("does not emit a completed session_end on an API-error assistant frame before a failed result", () => {
            const t = new ClaudeTranslator();
            const first = t.translate({
                type: "assistant",
                isApiErrorMessage: true,
                error: "unknown",
                message: {
                    stop_reason: "stop_sequence",
                    content: [{ type: "text", text: "API Error: 500 Internal Server Error" }],
                },
            });
            expect(first.some((e) => e.type === "session_end")).toBe(false);
            const second = t.translate({
                type: "result",
                is_error: true,
                api_error_status: 500,
                result: "API Error: 500 Internal Server Error",
            });
            const end = second.find((e) => e.type === "session_end") as any;
            expect(end).toBeDefined();
            expect(end.failed).toBe(true);
        });

        it("uses fallback message when result field is not a string", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                is_error: true,
                api_error_status: 429,
            });
            expect(events[0].type).toBe("error_result");
            expect((events[0] as any).code).toBe(429);
            expect((events[0] as any).message).toBe("API error 429");
        });

        it("surfaces error.message when result is absent — the spawn gate's error_during_execution frame shape", () => {
            // AgentMux's own synthesized frames (identity spawn gate,
            // agent_io.rs/input.rs) carry detail in error.message, not
            // result. This used to render as a bare "Agent encountered an
            // error" with the actionable text dropped (claudius v0.54.14
            // Agent1 live repro, 2026-08-09).
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                is_error: true,
                subtype: "error_during_execution",
                error: {
                    message:
                        "[AgentMux] no credentials for claude: the bound account was deleted or is unresolvable. Bind an account for this provider in Connectors → Accounts.",
                },
            });
            expect(events[0].type).toBe("error_result");
            expect((events[0] as any).code).toBe(0);
            expect((events[0] as any).message).toContain("Bind an account for this provider in Connectors → Accounts");
        });

        it("surfaces a string-typed error field when result and error.message are absent", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                is_error: true,
                error: "plain string error detail",
            });
            expect(events[0].type).toBe("error_result");
            expect((events[0] as any).message).toBe("plain string error detail");
        });

        it("surfaces the CLI's errors list when it is the only detail", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                is_error: true,
                subtype: "error_during_execution",
                num_turns: 0,
                errors: ["Error [ede_diagnostic] result_type=assistant stop_reason=end_turn"],
            });
            expect(events[0].type).toBe("error_result");
            expect((events[0] as any).message).toBe("Error [ede_diagnostic] result_type=assistant stop_reason=end_turn");
        });

        it("shows a --resume the CLI can't find as no error: the agent starts fresh", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                is_error: true,
                subtype: "error_during_execution",
                num_turns: 0,
                errors: ["No conversation found with session ID: 4973c054"],
            });
            expect(events.map((e) => e.type)).not.toContain("error_result");
            // A real failure that merely mentions it stays one.
            const quoted = t.translate({ type: "result", is_error: true, result: "No conversation found with session ID: x" });
            expect(quoted[0].type).toBe("error_result");
        });

        it("prefers result over error.message when both are present", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                is_error: true,
                result: "from result",
                error: { message: "from error.message" },
            });
            expect((events[0] as any).message).toBe("from result");
        });

        it("emits error_result with code 0 when is_error:true but no api_error_status (network/CLI error)", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                is_error: true,
                result: "Network connection lost",
            });
            expect(events).toHaveLength(2);
            expect(events[0].type).toBe("error_result");
            expect((events[0] as any).code).toBe(0);
            expect((events[0] as any).message).toBe("Network connection lost");
            expect(events[1]).toEqual({ type: "session_end", stats: {}, failed: true });
        });

        it("does not mark session_end failed when agentmux_stopped is true", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                subtype: "error_during_execution",
                is_error: true,
                agentmux_stopped: true,
                result: "Stopped by AgentMux: the Supervisor cancelled it because it looked stuck.",
            });
            expect(events).toHaveLength(2);
            expect(events[0].type).toBe("error_result");
            expect((events[0] as any).message).toBe(
                "Stopped by AgentMux: the Supervisor cancelled it because it looked stuck."
            );
            expect(events[1]).toEqual({ type: "session_end", stats: {} });
        });

        it("does NOT emit error_result when is_error is false", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "result",
                is_error: false,
                api_error_status: 0,
                cost_usd: 0.01,
            });
            expect(events).toHaveLength(1);
            expect(events[0]).toEqual({ type: "session_end", stats: { cost_usd: 0.01 } });
        });
    });

    // ── Edge cases ──────────────────────────────────────────────────────────

    describe("edge cases", () => {
        it("handles null/undefined input gracefully", () => {
            const t = new ClaudeTranslator();
            expect(t.translate(null)).toHaveLength(0);
            expect(t.translate(undefined)).toHaveLength(0);
            expect(t.translate("not an object")).toHaveLength(0);
        });

        it("handles assistant with empty content array", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({
                type: "assistant",
                message: { content: [] },
            });
            // Empty content has no tool_use AND no real text — a transitional
            // message, not a real final answer. session_end must NOT fire here
            // (SPEC_PERSISTENT_TURN_END_TEXT_GATE_2026_07_30.md).
            expect(events).toHaveLength(0);
        });

        it("handles assistant with no message", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({ type: "assistant" });
            expect(events).toHaveLength(0);
        });

        it("translates rate_limit_event to provider_waiting", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({ type: "rate_limit_event", retry_after_ms: 30000 });
            expect(events).toHaveLength(1);
            expect(events[0].type).toBe("provider_waiting");
            expect((events[0] as any).reason).toBe("rate_limited");
            expect((events[0] as any).retryAfterMs).toBe(30000);
        });

        it("translates rate_limit_event without retry_after_ms", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({ type: "rate_limit_event" });
            expect(events).toHaveLength(1);
            expect(events[0].type).toBe("provider_waiting");
            expect((events[0] as any).retryAfterMs).toBeNull();
        });

        // Claude Code 2.1.x reports usage this way on ordinary requests.
        it("a rate_limit_event that is only a usage report (allowed) is not a rate limit", () => {
            const t = new ClaudeTranslator();
            for (const status of ["allowed", "allowed_warning"]) {
                const events = t.translate({
                    type: "rate_limit_event",
                    rate_limit_info: { status, resetsAt: 1791619200, rateLimitType: "five_hour" },
                });
                expect(events).toEqual([]);
            }
        });

        it("a rejected rate_limit_event is a rate limit", () => {
            const t = new ClaudeTranslator();
            const events = t.translate({ type: "rate_limit_event", rate_limit_info: { status: "rejected", resetsAt: 1791619200 } });
            expect(events).toHaveLength(1);
            expect(events[0].type).toBe("provider_waiting");
            expect((events[0] as any).retryAfterMs).toBeNull();
        });

        it("reset clears all state", () => {
            const t = new ClaudeTranslator();
            // Build up some state
            t.translate({
                type: "stream_event",
                event: {
                    type: "content_block_start",
                    content_block: { type: "tool_use", id: "t5", name: "Edit" },
                },
            });
            t.translate({
                type: "stream_event",
                event: { type: "content_block_delta", delta: { type: "input_json_delta", partial_json: '{"x' } },
            });

            t.reset();

            // After reset, content_block_stop should not emit anything
            const events = t.translate({
                type: "stream_event",
                event: { type: "content_block_stop" },
            });
            expect(events).toHaveLength(0);
        });
    });


    // ── A Read's line numbers ───────────────────────────────────────────────
    describe("a Read's structured result", () => {
        const resultOf = (e: unknown): unknown => (e as { result: unknown }).result;
        const resultEvent = (content: unknown, toolUseResult: unknown) => ({
            type: "user",
            message: { role: "user", content: [{ type: "tool_result", tool_use_id: "r1", content }] },
            tool_use_result: toolUseResult,
        });

        it("keeps where the text sits in the file, and never the file text beside it", () => {
            const t = new ClaudeTranslator();
            const events = t.translate(
                resultEvent("     1\tone\n     2\ttwo", {
                    type: "text",
                    file: { filePath: "a.ts", content: "SECRET FILE TEXT", numLines: 2, startLine: 1, totalLines: 214 },
                })
            );
            expect(events[0]).toMatchObject({
                type: "tool_result",
                result: { content: "     1\tone\n     2\ttwo", range: { startLine: 1, numLines: 2, totalLines: 214 } },
            });
            expect(JSON.stringify(events[0])).not.toContain("SECRET FILE TEXT");
        });

        it("notes a read the CLI cut short at its token cap", () => {
            const t = new ClaudeTranslator();
            const events = t.translate(
                resultEvent("text", {
                    type: "text",
                    file: { filePath: "a.rs", content: "x", numLines: 1082, startLine: 1, totalLines: 1320, truncatedByTokenCap: true },
                })
            );
            expect((resultOf(events[0]) as { range: unknown }).range).toEqual({
                startLine: 1,
                numLines: 1082,
                totalLines: 1320,
                truncatedByTokenCap: true,
            });
        });

        it("adds nothing for an image or any other structured result", () => {
            const t = new ClaudeTranslator();
            const img = t.translate(
                resultEvent([{ type: "image", source: { type: "base64", data: "AA" } }], { type: "image", file: { base64: "AA" } })
            );
            expect(resultOf(img[0])).toEqual([{ type: "image", source: { type: "base64", data: "AA" } }]);
            const plain = t.translate(resultEvent("hello", { type: "unchanged" }));
            expect(resultOf(plain[0])).toEqual({ content: "hello" });
        });
    });

    // ── An Edit's or Write's patch ──────────────────────────────────────────
    describe("an Edit's or Write's structured result", () => {
        const resultOf = (e: unknown): Record<string, unknown> => (e as { result: Record<string, unknown> }).result;
        const resultEvent = (toolUseResult: unknown) => ({
            type: "user",
            message: {
                role: "user",
                content: [{ type: "tool_result", tool_use_id: "e1", content: "The file a.ts has been updated successfully." }],
            },
            tool_use_result: toolUseResult,
        });

        it("keeps where the change landed, without the diff text or the old file", () => {
            const t = new ClaudeTranslator();
            const events = t.translate(
                resultEvent({
                    filePath: "a.ts",
                    originalFile: "THE WHOLE OLD FILE",
                    structuredPatch: [
                        {
                            oldStart: 106,
                            oldLines: 7,
                            newStart: 106,
                            newLines: 8,
                            lines: [" c1", " c2", " c3", "-old", "+new1", "+new2", " c4", " c5", " c6"],
                        },
                    ],
                })
            );
            // Three context lines come first (106-108), so the change starts at 109.
            expect(resultOf(events[0]).patch).toEqual([{ start: 109, end: 110, added: 2, removed: 1 }]);
            expect(resultOf(events[0]).content).toBe("The file a.ts has been updated successfully.");
            const json = JSON.stringify(events[0]);
            expect(json).not.toContain("THE WHOLE OLD FILE");
            expect(json).not.toContain("+new1");
        });

        it("places a deletion where the next line now sits, and reports each hunk", () => {
            const t = new ClaudeTranslator();
            const events = t.translate(
                resultEvent({
                    structuredPatch: [
                        { oldStart: 10, oldLines: 3, newStart: 10, newLines: 2, lines: [" a", "-b", " c"] },
                        { oldStart: 40, oldLines: 1, newStart: 39, newLines: 2, lines: ["+x", " y", "\\ No newline at end of file"] },
                    ],
                })
            );
            expect(resultOf(events[0]).patch).toEqual([
                { start: 11, end: 11, added: 0, removed: 1 },
                { start: 39, end: 39, added: 1, removed: 0 },
            ]);
        });

        it("notes whether a Write created the file or replaced one", () => {
            const t = new ClaudeTranslator();
            const created = t.translate(resultEvent({ type: "create", filePath: "a.ts", content: "x", structuredPatch: [] }));
            expect(resultOf(created[0])).toMatchObject({ patch: [], writeKind: "create" });
            const updated = t.translate(
                resultEvent({ type: "update", structuredPatch: [{ newStart: 1, lines: ["-a", "+b"] }] })
            );
            expect(resultOf(updated[0])).toMatchObject({ writeKind: "update", patch: [{ start: 1, end: 1, added: 1, removed: 1 }] });
        });

        it("adds nothing for a result with no patch", () => {
            const t = new ClaudeTranslator();
            expect(resultOf(t.translate(resultEvent({ type: "other" }))[0])).toEqual({
                content: "The file a.ts has been updated successfully.",
            });
        });
    });
});

// A live reply's lines carry no stop_reason: `message_delta` says it afterwards. Ending the turn at the line left the
// pane reading "Worked", with Escape doing nothing, while the agent went on (#53790).
describe("ClaudeTranslator: when a streamed reply ends the turn", () => {
    const wrap = (event: any, parent: string | null = null) => ({ type: "stream_event", event, parent_tool_use_id: parent });
    const words = "Working on the job.";
    const start = wrap({ type: "message_start", message: { id: "msg_1", role: "assistant", content: [] } });
    const fragment = wrap({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: words } });
    const line = { type: "assistant", message: { id: "msg_1", role: "assistant", content: [{ type: "text", text: words }], stop_reason: null } };
    const delta = (stop_reason: string, parent: string | null = null) => wrap({ type: "message_delta", delta: { stop_reason } }, parent);
    const stop = wrap({ type: "message_stop" });
    const ends = (t: ClaudeTranslator, frames: unknown[]) => frames.map((f) => t.translate(f).some((e) => e.type === "session_end"));

    it("does not end it when a tool call is coming", () => {
        expect(ends(new ClaudeTranslator(), [start, fragment, line, delta("tool_use"), stop])).toEqual([false, false, false, false, false]);
    });

    it("ends it at the stop reason of a final reply, once", () => {
        expect(ends(new ClaudeTranslator(), [start, fragment, line, delta("end_turn"), stop])).toEqual([false, false, false, true, false]);
    });

    it("ends it at message_stop when no stop reason came", () => {
        expect(ends(new ClaudeTranslator(), [start, fragment, line, stop])).toEqual([false, false, false, true]);
    });

    it("is not dropped by a helper that starts a reply or is given its prompt meanwhile", () => {
        const helperStart = wrap({ type: "message_start", message: { id: "msg_h", role: "assistant", content: [] } }, "toolu_1");
        const prompt = { type: "user", message: { role: "user", content: "go" }, parent_tool_use_id: "toolu_1" };
        expect(ends(new ClaudeTranslator(), [start, fragment, line, helperStart, prompt, delta("end_turn")])).toEqual([false, false, false, false, false, true]);
    });

    it("is not moved by a helper's stop reason", () => {
        expect(ends(new ClaudeTranslator(), [start, fragment, line, delta("end_turn", "toolu_1"), delta("tool_use")])).toEqual([false, false, false, false, false]);
    });
});
