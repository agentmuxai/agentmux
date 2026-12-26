// Copyright 2025, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { SessionStats, StreamEvent } from "../../../agent-model/types";
import { announced, deviceOrigin, isInjected, originFields, type OutputTranslator } from "./translator";
import { ToolCorrelator, wrapOutput } from "./tool-correlation";

/**
 * Translates Gemini CLI `--output-format stream-json` events into StreamEvent format.
 *
 * Gemini emits NDJSON with these event types:
 *   {"type":"init","session_id":"...","model":"..."}
 *   {"type":"message","role":"user","content":"..."}
 *   {"type":"message","role":"assistant","content":"chunk","delta":true}  // streamed text chunks
 *   {"type":"tool_use","tool_name":"...","tool_id":"...","parameters":{...}}
 *   {"type":"tool_result","tool_id":"...","status":"success"|"error","output":"..."}
 *   {"type":"result","status":"success","stats":{...}}
 *
 * Notes:
 *   - assistant delta messages each carry an incremental chunk (not accumulated text).
 *     The stream-parser handles accumulation via consecutive TextEvents with the same node.
 *   - tool_use and tool_result arrive as discrete events (not streaming).
 */
export class GeminiTranslator implements OutputTranslator {
    // Correlates tool_id → tool_name so tool_result reports the right tool name.
    private tools = new ToolCorrelator();

    /**
     * `replay`: translating stored history rather than a live stream. The CLI
     * echoes each prompt into the transcript as {"type":"message","role":
     * "user"}. Live, the pane already shows the message optimistically, so the
     * echo is dropped there; on replay it is the only record of what the user
     * said, so it becomes a `user_message` — the same event the Claude
     * translator emits for its persisted user lines. Without this every user
     * message vanished when a Gemini-family pane was reloaded (Phase 5
     * groundwork, SPEC_AGENT_PANE_BOUNDED_LIVE_WINDOW_MIGRATION_2026_09_23.md
     * §6.3.6).
     */
    constructor(private readonly opts: { replay?: boolean } = {}) {}

    translate(rawEvent: any): StreamEvent[] {
        if (!rawEvent || typeof rawEvent !== "object") return [];

        const type: string = rawEvent.type ?? "";

        switch (type) {
            case "init":
                // Lifecycle event — no display content
                return [];

            case "result": {
                // Gemini's turn-end → the provider-agnostic `session_end` the
                // conversation reducer uses to finalize the turn (which stops the
                // working spinner). Mirrors the claude/codex translators.
                const out: StreamEvent[] = [];
                // A non-"success" result surfaces its error first, like the codex
                // turn.failed case — otherwise it stops the spinner silently and
                // reads as a success.
                if (rawEvent.status && rawEvent.status !== "success") {
                    const msg: string =
                        rawEvent.error?.message ?? rawEvent.error ?? rawEvent.message ?? `gemini turn ${rawEvent.status}`;
                    out.push({ type: "text", content: `**Error:** ${msg}` });
                }
                const stats: SessionStats = {};
                const s = rawEvent.stats;
                if (s && typeof s === "object") {
                    if (typeof s.input_tokens === "number") stats.input_tokens = s.input_tokens;
                    if (typeof s.output_tokens === "number") stats.output_tokens = s.output_tokens;
                }
                out.push({ type: "session_end", stats });
                return out;
            }

            case "message": {
                if (rawEvent.role === "user") {
                    const content = rawEvent.content;
                    if (typeof content !== "string" || !content) return [];
                    // srv signs the echo it matched to a delivery (amx.origin); an unmatched echo keeps
                    // today's reading until the origin is recorded for every Gemini turn. No invented
                    // timestamp: parseHistoryLines stamps the node from its line's stored receive time.
                    if (this.opts.replay) return [{ type: "user_message", message: content, ...originFields(rawEvent, false) }];
                    // Live, the pane already shows what it sent. srv marks the echo of a message no pane
                    // showed (amx.via), and that one has no row until this adds it.
                    const fromDevice = deviceOrigin(rawEvent);
                    if (!fromDevice && !isInjected(rawEvent)) return [];
                    return [
                        {
                            type: "user_message",
                            message: content,
                            timestamp: Date.now(),
                            ...(fromDevice ? { fromDevice } : {}),
                            ...originFields(announced(rawEvent), true),
                        },
                    ];
                }
                if (rawEvent.role !== "assistant") return [];
                const content: string = rawEvent.content ?? "";
                if (!content) return [];
                // Each delta is an incremental chunk; the stream-parser accumulates them
                return [{ type: "text", content }];
            }

            case "tool_use": {
                const toolName: string = rawEvent.tool_name ?? "unknown";
                const toolId: string = rawEvent.tool_id ?? `tool-${Date.now()}`;
                const params: Record<string, any> = rawEvent.parameters ?? {};
                return [this.tools.call(toolName, toolId, params)];
            }

            case "tool_result": {
                const toolId: string = rawEvent.tool_id ?? "";
                const status: "success" | "failed" = rawEvent.status === "success" ? "success" : "failed";
                const output = rawEvent.output ?? "";
                return [this.tools.result(toolId, status, wrapOutput(output))];
            }

            default:
                return [];
        }
    }

    reset(): void {
        this.tools.reset();
    }
}
