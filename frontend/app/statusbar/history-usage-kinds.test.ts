// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { kindLabel, kindNote } from "./history-usage-kinds";

describe("the conversation history's kinds", () => {
    it("name what the person's and the agent's text, and everything other agents send, are", () => {
        expect(kindLabel("messages")).toBe("Prose");
        expect(kindLabel("jekts")).toBe("From other agents");
    });

    it("explain those two on hover, and say nothing more about the others", () => {
        expect(kindNote("messages")).toBe("What you and the agent wrote");
        expect(kindNote("jekts")).toBe("Messages from agents, services and schedules");
        for (const key of ["thinking", "tool_calls", "tool_results", "something_new"]) expect(kindNote(key)).toBeNull();
    });

    it("keeps the other names as they were", () => {
        expect(kindLabel("thinking")).toBe("Thinking");
        expect(kindLabel("tool_calls")).toBe("Tool calls");
        expect(kindLabel("tool_results")).toBe("Tool results");
        expect(kindLabel("something_new")).toBe("Other");
    });
});
