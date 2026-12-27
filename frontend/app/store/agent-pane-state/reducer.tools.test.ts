// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { update } from "./reducer";
import { COMPACTION_HEURISTIC_SUPPRESS_MS } from "./types";
import { liveReading, mk, ready, streaming } from "./reducer-test-fixtures";

describe("agent-pane-state reducer: tools and tokens", () => {
    describe("ToolStart and ToolEnd", () => {
        it("records tool name and argument when arg is provided", () => {
            const s0 = ready(100);
            const r = update(s0, { type: "ToolStart", id: "t1", name: "bash", arg: "git status" }, 150);
            expect(r.state.currentTool).toBe("bash");
            expect(r.state.currentToolArg).toBe("git status");
            expect(r.state.activity.tools).toHaveLength(1);
            expect(r.state.activity.tools[0].id).toBe("t1");
        });

        it("records null currentToolArg when tool started without an argument", () => {
            const s0 = ready(100);
            const r = update(s0, { type: "ToolStart", id: "t2", name: "read" }, 150);
            expect(r.state.currentTool).toBe("read");
            expect(r.state.currentToolArg).toBeNull();
        });

        it("clears currentTool and currentToolArg on ToolEnd", () => {
            const s0 = update(ready(100), { type: "ToolStart", id: "t1", name: "bash", arg: "test" }, 150).state;
            const r = update(s0, { type: "ToolEnd", id: "t1" }, 200);
            expect(r.state.currentTool).toBeNull();
            expect(r.state.currentToolArg).toBeNull();
            expect(r.state.activity.tools).toHaveLength(0);
        });
    });

    describe("TokensIn and compaction heuristic", () => {
        it("suppresses compaction heuristic just inside the real boundary window", () => {
            const base = ready(100);
            const withCompaction = {
                ...base,
                context: liveReading(50_000),
                lastCompactionBoundaryAt: 1_000,
            };
            // 1ms before suppress timeout expires
            const nowMs = 1_000 + COMPACTION_HEURISTIC_SUPPRESS_MS - 1;
            const r = update(withCompaction, { type: "TokensIn", input: 5_000 }, nowMs);
            const compacted = r.events.find((e) => e.type === "context-compacted");
            expect(compacted).toBeUndefined();
        });

        it("fires compaction heuristic exactly at the real boundary window expiration", () => {
            const base = ready(100);
            const withCompaction = {
                ...base,
                context: liveReading(50_000),
                lastCompactionBoundaryAt: 1_000,
            };
            const nowMs = 1_000 + COMPACTION_HEURISTIC_SUPPRESS_MS;
            const r = update(withCompaction, { type: "TokensIn", input: 5_000 }, nowMs);
            const compacted = r.events.find((e) => e.type === "context-compacted");
            expect(compacted).toBeDefined();
            expect(compacted).toMatchObject({
                type: "context-compacted",
                tokensBefore: 50_000,
                tokensAfter: 5_000,
                source: "heuristic",
            });
        });

        it("fires compaction heuristic just past the real boundary window expiration", () => {
            const base = ready(100);
            const withCompaction = {
                ...base,
                context: liveReading(50_000),
                lastCompactionBoundaryAt: 1_000,
            };
            const nowMs = 1_000 + COMPACTION_HEURISTIC_SUPPRESS_MS + 1;
            const r = update(withCompaction, { type: "TokensIn", input: 5_000 }, nowMs);
            const compacted = r.events.find((e) => e.type === "context-compacted");
            expect(compacted).toBeDefined();
        });

        it("does not detect compaction when previous tokens is exactly 10,000", () => {
            const s0 = { ...ready(100), context: liveReading(10_000) };
            const r = update(s0, { type: "TokensIn", input: 2_000 }, 200);
            expect(r.events.some((e) => e.type === "context-compacted")).toBe(false);
        });

        it("detects compaction when previous tokens is strictly greater than 10,000", () => {
            const s0 = { ...ready(100), context: liveReading(10_001) };
            const r = update(s0, { type: "TokensIn", input: 2_000 }, 200);
            expect(r.events.some((e) => e.type === "context-compacted")).toBe(true);
        });

        it("does not detect compaction when new input is exactly half of previous tokens", () => {
            const s0 = { ...ready(100), context: liveReading(20_000) };
            const r = update(s0, { type: "TokensIn", input: 10_000 }, 200);
            expect(r.events.some((e) => e.type === "context-compacted")).toBe(false);
        });

        it("detects compaction when new input is strictly less than half of previous tokens", () => {
            const s0 = { ...ready(100), context: liveReading(20_000) };
            const r = update(s0, { type: "TokensIn", input: 9_999 }, 200);
            expect(r.events.some((e) => e.type === "context-compacted")).toBe(true);
        });
    });

    describe("TokensOut", () => {
        it("records output tokens when output arrives before any input tokens", () => {
            const s0 = ready(100);
            expect(s0.turnTokens).toBeNull();
            const r = update(s0, { type: "TokensOut", output: 120 }, 150);
            expect(r.state.turnTokens).toBeDefined();
            expect(r.state.turnTokens?.input).toBe(0);
            expect(r.state.turnTokens?.output).toBe(120);
        });
    });

    describe("ToolProgress", () => {
        it("is a no-op for an unknown tool id", () => {
            const s0 = update(ready(100), { type: "ToolStart", id: "t1", name: "bash" }, 150).state;
            const r = update(s0, { type: "ToolProgress", id: "unknown", text: "running..." });
            expect(r.state).toBe(s0);
        });

        it("updates progress on the first tool in the list", () => {
            const s0 = update(ready(100), { type: "ToolStart", id: "t1", name: "bash" }, 150).state;
            const r = update(s0, { type: "ToolProgress", id: "t1", text: "compiling..." });
            expect(r.state.activity.tools[0].progress).toBe("compiling...");
        });

        it("is a no-op when progress text is identical to current progress", () => {
            let s = update(ready(100), { type: "ToolStart", id: "t1", name: "bash" }, 150).state;
            s = update(s, { type: "ToolProgress", id: "t1", text: "compiling..." }).state;
            const r = update(s, { type: "ToolProgress", id: "t1", text: "compiling..." });
            expect(r.state).toBe(s);
        });

        it("updates only the target tool when two tools are active", () => {
            let s = update(ready(100), { type: "ToolStart", id: "t1", name: "bash" }, 150).state;
            s = update(s, { type: "ToolStart", id: "t2", name: "read" }, 160).state;
            s = update(s, { type: "ToolProgress", id: "t1", text: "step 1" }).state;

            const r = update(s, { type: "ToolProgress", id: "t2", text: "reading..." });
            expect(r.state.activity.tools[0].progress).toBe("step 1");
            expect(r.state.activity.tools[1].progress).toBe("reading...");
        });
    });

    describe("ToolOutput", () => {
        it("is a no-op for an unknown tool id", () => {
            const s0 = update(ready(100), { type: "ToolStart", id: "t1", name: "bash" }, 150).state;
            const r = update(s0, { type: "ToolOutput", id: "unknown", at: 200 });
            expect(r.state).toBe(s0);
        });

        it("sets outputAt on the first tool in the list", () => {
            const s0 = update(ready(100), { type: "ToolStart", id: "t1", name: "bash" }, 150).state;
            const r = update(s0, { type: "ToolOutput", id: "t1", at: 200 });
            expect(r.state.activity.tools[0].outputAt).toBe(200);
        });

        it("updates only the target tool when multiple tools exist", () => {
            let s = update(ready(100), { type: "ToolStart", id: "t1", name: "bash" }, 150).state;
            s = update(s, { type: "ToolStart", id: "t2", name: "read" }, 160).state;

            const r = update(s, { type: "ToolOutput", id: "t2", at: 250 });
            expect(r.state.activity.tools[0].outputAt).toBeUndefined();
            expect(r.state.activity.tools[1].outputAt).toBe(250);
        });
    });

    describe("ThinkingHeadline", () => {
        it("updates thinkingHeadline when changed", () => {
            const s0 = ready(100);
            const r = update(s0, { type: "ThinkingHeadline", text: "Planning next step" });
            expect(r.state.activity.thinkingHeadline).toBe("Planning next step");
        });

        it("is a no-op when thinkingHeadline is identical", () => {
            const s0 = update(ready(100), { type: "ThinkingHeadline", text: "Planning" }).state;
            const r = update(s0, { type: "ThinkingHeadline", text: "Planning" });
            expect(r.state).toBe(s0);
        });
    });

    describe("OutputStreamed", () => {
        it("is a no-op when chars <= 0 or turnTokens is null", () => {
            const noTokens = ready(100);
            expect(update(noTokens, { type: "OutputStreamed", chars: 10, kind: "text" }, 150).state).toBe(noTokens);

            const withTokens = update(ready(100), { type: "TokensIn", input: 100 }, 150).state;
            expect(update(withTokens, { type: "OutputStreamed", chars: 0, kind: "text" }, 160).state).toBe(withTokens);
            expect(update(withTokens, { type: "OutputStreamed", chars: -5, kind: "text" }, 160).state).toBe(withTokens);
        });

        it("accumulates streamed characters across multiple chunks", () => {
            const s0 = update(ready(100), { type: "TokensIn", input: 100 }, 150).state;
            const s1 = update(s0, { type: "OutputStreamed", chars: 20, kind: "text" }, 160).state;
            expect(s1.turnTokens?.streamedChars).toBe(20);

            const s2 = update(s1, { type: "OutputStreamed", chars: 35, kind: "thinking" }, 170).state;
            expect(s2.turnTokens?.streamedChars).toBe(55);
        });
    });
});
