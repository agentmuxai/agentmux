// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { ClaudeTranslator } from "./claude-translator";

const suggestion = {
    type: "prompt_suggestion",
    suggestion: "Show the diff",
    uuid: "11111111-1111-1111-1111-111111111111",
    session_id: "sess",
};

describe("ClaudeTranslator prompt_suggestion", () => {
    it("keeps the suggestion off the transcript and offers it to the pane", () => {
        const translator = new ClaudeTranslator();
        expect(translator.translate(suggestion)).toEqual([]);
        expect(translator.takePromptSuggestion()).toBe("Show the diff");
        expect(translator.takePromptSuggestion()).toBeNull();
    });

    it("drops an empty suggestion", () => {
        const translator = new ClaudeTranslator();
        expect(translator.translate({ ...suggestion, suggestion: "  " })).toEqual([]);
        expect(translator.takePromptSuggestion()).toBeNull();
    });

    it("does not surface a suggestion while replaying history", () => {
        const translator = new ClaudeTranslator({ replay: true });
        expect(translator.translate(suggestion)).toEqual([]);
        expect(translator.takePromptSuggestion()).toBeNull();
    });

    it("forgets a suggestion on reset", () => {
        const translator = new ClaudeTranslator();
        translator.translate(suggestion);
        translator.reset();
        expect(translator.takePromptSuggestion()).toBeNull();
    });
});
