// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One raw line to the pane's events, live (stream-pipeline.ts) and on reload (parseHistoryLines.ts) alike: the
 * harness's own translator, and AgentMux's error lines, which no translator but Claude's reads.
 */

import type { StreamEvent } from "../../../agent-model/types";
import { ClaudeTranslator } from "./claude-translator";
import type { OutputTranslator } from "./translator";

/** srv writes its errors in Claude's shape whatever the harness (`blockcontroller/subprocess/`). */
function agentMuxError(raw: unknown): StreamEvent | null {
    const frame = raw as { type?: unknown; is_error?: unknown; error?: { message?: unknown } } | null;
    const message = frame?.error?.message;
    if (frame?.type !== "result" || frame.is_error !== true || typeof message !== "string") return null;
    return message.startsWith("[AgentMux]") ? { type: "error_result", code: 0, message } : null;
}

export function translateFrame(translator: OutputTranslator, raw: unknown): StreamEvent[] {
    const events = translator.translate(raw);
    const own = translator instanceof ClaudeTranslator ? null : agentMuxError(raw);
    // Ahead of the translator's own events: where the line ends the turn, the words are part of it.
    return own ? [own, ...events] : events;
}
