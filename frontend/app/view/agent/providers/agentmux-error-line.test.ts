// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * srv writes its own errors (a queued message that could not be sent, a container command that failed) as a
 * Claude-shaped `result` line into every harness's transcript. Every pane shows the words, live and after a reload.
 */

import { describe, expect, it } from "vitest";
import { parseHistoryLines } from "../parseHistoryLines";
import { translateFrame } from "./translate-frame";
import { createTranslator } from "./translator-factory";

const WORDS = "[AgentMux] queued message could not be sent: no lease";
const line = { type: "result", is_error: true, subtype: "error_during_execution", error: { message: WORDS } };
const FORMATS = ["claude-stream-json", "codex-json", "gemini-json", "kimi-stream-json", "agy-stream-json", "acp", "opencode-acp", "msp"];

describe("AgentMux's own error line", () => {
    it("is one error row on every harness, live", () => {
        for (const format of FORMATS) {
            const events = translateFrame(createTranslator(format), line);
            expect(events.filter((e) => e.type === "error_result"), format).toEqual([{ type: "error_result", code: 0, message: WORDS }]);
        }
    });

    it("is there after a reload of a Codex pane, and again for a second failure with the same words", () => {
        const { nodes } = parseHistoryLines([line, line].map((l) => JSON.stringify(l)), "codex-json");
        expect(JSON.stringify(nodes).split(WORDS).length - 1).toBe(2);
    });

    it("leaves a harness's own result line to its translator", () => {
        const own = { type: "result", is_error: true, error: { message: "quota exceeded" }, status: "error" };
        expect(translateFrame(createTranslator("gemini-json"), own)).toEqual(createTranslator("gemini-json").translate(own));
    });
});
