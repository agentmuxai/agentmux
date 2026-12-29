// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi, beforeEach } from "vitest";
import {
    createStreamPipeline,
    createStreamState,
    parseRecords,
    pushReleasedJekts,
    resetStream,
} from "./stream-pipeline";
import type { ContextDeliveryNode, DocumentNode } from "../../agent-model/types";
import { restoreTitleOnContinue } from "./hooks/useBlockActivity";

const TEST_AGENT_NAME = "test-agent";

vi.mock("./hooks/useBlockActivity", () => ({
    restoreTitleOnContinue: vi.fn(),
}));

function makeMockDeps(overrides: Partial<Parameters<typeof createStreamPipeline>[1]> = {}) {
    const dispatchedPane: any[] = [];
    const dispatchedDoc: any[] = [];
    const queuedNew: any[] = [];
    const queuedUpdated: any[] = [];
    const queuedToolChunks: any[] = [];
    const finalizeTurnCalls: any[] = [];
    const memoryCatchUpCalls: any[] = [];
    const memoryTriggerCalls: any[] = [];
    let memoryMaybeFireDeferredCalls = 0;
    let memoryHiding = false;
    let sessionEndReinjectionNode: DocumentNode | null = null;
    let truncateHonored = true;

    const queue: any = {
        pushNewNode: vi.fn((node) => queuedNew.push(node)),
        pushUpdatedNode: vi.fn((node) => queuedUpdated.push(node)),
        pushToolChunk: vi.fn((toolId, chunk) => queuedToolChunks.push({ toolId, chunk })),
        scheduleFlush: vi.fn(),
        flushNow: vi.fn(),
        resetAll: vi.fn(),
        hasPendingNewOrUpdated: vi.fn(() => queuedNew.length > 0 || queuedUpdated.length > 0),
        pendingNewNodes: vi.fn(() => [...queuedNew]),
    };

    const rawQueue: any = {
        pushNewNode: vi.fn(),
        pushUpdatedNode: vi.fn(),
        pushToolChunk: vi.fn(),
        scheduleFlush: vi.fn(),
        flushNow: vi.fn(),
        resetAll: vi.fn(),
        hasPendingNewOrUpdated: vi.fn(() => false),
        pendingNewNodes: vi.fn(() => []),
    };

    const memory: any = {
        catchUp: vi.fn(async (ts, reason, opts) => {
            memoryCatchUpCalls.push({ ts, reason, opts });
        }),
        trigger: vi.fn(async (ts, reason, uuid) => {
            memoryTriggerCalls.push({ ts, reason, uuid });
        }),
        isHiding: vi.fn(() => memoryHiding),
        onSessionEnd: vi.fn(() => sessionEndReinjectionNode),
        maybeFireDeferred: vi.fn(() => {
            memoryMaybeFireDeferredCalls++;
        }),
    };

    const model: any = {
        dispatchPane: vi.fn((cmd) => {
            dispatchedPane.push(cmd);
            return [];
        }),
        dispatchDoc: vi.fn((action) => {
            dispatchedDoc.push(action);
            return truncateHonored ? [{ type: "truncate-applied" }] : [];
        }),
    };

    const deps: any = {
        blockId: "block-test-1",
        agentName: TEST_AGENT_NAME,
        model,
        documentNodes: vi.fn(() => []),
        queue,
        rawQueue,
        memory,
        currentContextWindow: vi.fn(() => 200_000),
        isNewSession: vi.fn((raw: any) => raw?.type === "system" && raw?.subtype === "init"),
        readThinkingHeadline: vi.fn((raw: any) =>
            raw?.type === "thinking_headline" ? raw?.text : null
        ),
        readsUsage: true,
        finalizeTurn: vi.fn((stats) => {
            finalizeTurnCalls.push(stats);
        }),
        ...overrides,
    };

    return {
        deps,
        dispatchedPane,
        dispatchedDoc,
        queuedNew,
        queuedUpdated,
        queuedToolChunks,
        finalizeTurnCalls,
        memoryCatchUpCalls,
        memoryTriggerCalls,
        get memoryMaybeFireDeferredCalls() {
            return memoryMaybeFireDeferredCalls;
        },
        setMemoryHiding: (h: boolean) => {
            memoryHiding = h;
        },
        setSessionEndReinjectionNode: (n: DocumentNode | null) => {
            sessionEndReinjectionNode = n;
        },
        setTruncateHonored: (h: boolean) => {
            truncateHonored = h;
        },
    };
}

describe("stream-pipeline", () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    describe("createStreamState and createStreamPipeline", () => {
        it("initializes state with empty lineBuffer, parser, and no seen ids", () => {
            const st = createStreamState("claude-stream-json", "agent-alpha");
            expect(st.lineBuffer).toBe("");
            expect(st.nodeIdSet.size).toBe(0);
            expect(st.lastSeenModelId).toBeUndefined();
            expect(st.lastUsageMessageId).toBeUndefined();
            expect(st.awaitingCompactionSize).toBeNull();
            expect(st.pendingStreamedChars).toBe(0);
            expect(st.pendingStreamedKind).toBeUndefined();
            expect(st.parser).toBeDefined();
            expect(st.translator).toBeDefined();
        });

        it("initializes state when agentName is omitted", () => {
            const st = createStreamState("claude-stream-json", undefined);
            expect(st.parser).toBeDefined();
        });

        it("constructs a pipeline with frame sink wired up", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);
            expect(pipeline.st).toBe(st);
            expect(pipeline.deps).toBe(deps);
            expect(pipeline.sink).toBeDefined();
            expect(typeof pipeline.sink.node).toBe("function");
            expect(typeof pipeline.sink.placeReleased).toBe("function");
            expect(typeof pipeline.sink.compactBoundary).toBe("function");
            expect(typeof pipeline.sink.sessionOutcome).toBe("function");
            expect(typeof pipeline.sink.memoryInjected).toBe("function");
        });
    });

    describe("pushReleasedJekts", () => {
        it("drains released jekts from parser, stamps timestamp if missing, and queues as new nodes", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const jekt1 = { id: "jekt-1", type: "jekt", content: "hello" } as any;
            const jekt2 = { id: "jekt-2", type: "jekt", timestamp: 12345 } as any;

            vi.spyOn(st.parser, "drainReleased").mockReturnValue([jekt1, jekt2]);

            pushReleasedJekts(st, deps.queue);

            expect(queuedNew).toHaveLength(2);
            expect(queuedNew[0].id).toBe("jekt-1");
            expect(queuedNew[0].timestamp).toBeTypeOf("number");
            expect(queuedNew[1].id).toBe("jekt-2");
            expect(queuedNew[1].timestamp).toBe(12345);
            expect(st.nodeIdSet.has("jekt-1")).toBe(true);
            expect(st.nodeIdSet.has("jekt-2")).toBe(true);
        });

        it("deduplicates already-seen jekts", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            st.nodeIdSet.add("jekt-already-seen");
            const jekt1 = { id: "jekt-already-seen", type: "jekt" } as any;

            vi.spyOn(st.parser, "drainReleased").mockReturnValue([jekt1]);

            pushReleasedJekts(st, deps.queue);

            expect(queuedNew).toHaveLength(0);
        });
    });

    describe("resetStream", () => {
        it("handles fileop replace by invalidating context and clearing awaitingCompactionSize", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            st.awaitingCompactionSize = { id: "card-1" } as any;
            const { deps, dispatchedPane, dispatchedDoc } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            resetStream(pipeline, "replace");

            expect(dispatchedPane).toEqual([
                { type: "ContextInvalidated", reason: "transcript_replaced" },
            ]);
            expect(st.awaitingCompactionSize).toBeNull();
            expect(dispatchedDoc).toHaveLength(0);
            expect(deps.queue.resetAll).not.toHaveBeenCalled();
        });

        it("handles fileop delete identically to replace", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            st.awaitingCompactionSize = { id: "card-1" } as any;
            const { deps, dispatchedPane, dispatchedDoc } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            resetStream(pipeline, "delete");

            expect(dispatchedPane).toEqual([
                { type: "ContextInvalidated", reason: "transcript_replaced" },
            ]);
            expect(st.awaitingCompactionSize).toBeNull();
            expect(dispatchedDoc).toHaveLength(0);
            expect(deps.queue.resetAll).not.toHaveBeenCalled();
        });

        it("suppresses truncate if doc dispatch does not honor it", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            st.lineBuffer = "leftover";
            st.nodeIdSet.add("n1");
            const { deps, dispatchedPane, dispatchedDoc, setTruncateHonored } = makeMockDeps();
            setTruncateHonored(false);
            const pipeline = createStreamPipeline(st, deps);

            resetStream(pipeline, "truncate", false);

            expect(dispatchedDoc).toEqual([{ type: "StreamTruncate", reason: "fileop" }]);
            expect(deps.queue.resetAll).not.toHaveBeenCalled();
            expect(st.lineBuffer).toBe("leftover");
            expect(st.nodeIdSet.has("n1")).toBe(true);
            expect(dispatchedPane).toHaveLength(0);
        });

        it("resets queue, parser, translator, nodeIdSet and dispatches TurnReset when truncate is honored", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            st.lineBuffer = "some-partial-line";
            st.nodeIdSet.add("node-1");
            const { deps, dispatchedPane, dispatchedDoc, setTruncateHonored } = makeMockDeps();
            setTruncateHonored(true);
            const pipeline = createStreamPipeline(st, deps);

            const resetTranslatorSpy = vi.spyOn(st.translator, "reset");
            const resetParserSpy = vi.spyOn(st.parser, "reset");

            resetStream(pipeline, "truncate", false);

            expect(dispatchedDoc).toEqual([{ type: "StreamTruncate", reason: "fileop" }]);
            expect(deps.queue.resetAll).toHaveBeenCalledTimes(1);
            expect(st.lineBuffer).toBe("");
            expect(resetTranslatorSpy).toHaveBeenCalled();
            expect(resetParserSpy).toHaveBeenCalled();
            expect(st.nodeIdSet.size).toBe(0);
            expect(dispatchedPane).toEqual([{ type: "TurnReset" }]);
        });

        it("passes new_transcript reason when newTranscript is true", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedDoc, setTruncateHonored } = makeMockDeps();
            setTruncateHonored(true);
            const pipeline = createStreamPipeline(st, deps);

            resetStream(pipeline, "truncate", true);

            expect(dispatchedDoc).toEqual([{ type: "StreamTruncate", reason: "new_transcript" }]);
        });
    });

    describe("parseRecords: line buffering and error resilience", () => {
        it("buffers partial lines across calls until newline arrives", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const line = JSON.stringify({
                type: "assistant",
                message: { role: "assistant", content: [{ type: "text", text: "chunked output" }] },
            });

            parseRecords(pipeline, line.slice(0, 20));
            expect(st.lineBuffer).toBe(line.slice(0, 20));
            expect(queuedNew).toHaveLength(0);

            parseRecords(pipeline, line.slice(20) + "\n");
            expect(st.lineBuffer).toBe("");
            expect(queuedNew.length).toBeGreaterThan(0);
        });

        it("drops line buffer if it exceeds 10MB without newline", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);
            const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});

            st.lineBuffer = "x".repeat(10_000_001);
            parseRecords(pipeline, "more");

            expect(warnSpy).toHaveBeenCalledWith(
                expect.stringContaining("line buffer exceeded 10MB, dropping")
            );
            expect(st.lineBuffer).toBe("");
            warnSpy.mockRestore();
        });

        it("skips blank and empty lines", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(pipeline, "   \n\n\t\n   \r\n");
            expect(queuedNew).toHaveLength(0);
        });

        it("skips non-JSON lines without parsing errors", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);
            const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});

            parseRecords(pipeline, "Claude Code CLI v1.0.0\n[info] connected\n");
            expect(queuedNew).toHaveLength(0);
            expect(warnSpy).not.toHaveBeenCalled();
            warnSpy.mockRestore();
        });

        it("catches malformed JSON lines and continues processing subsequent lines", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);
            const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});

            const validLine = JSON.stringify({
                type: "assistant",
                message: { role: "assistant", content: [{ type: "text", text: "valid message" }] },
            });

            parseRecords(pipeline, '{"broken": json\n' + validLine + "\n");

            expect(warnSpy).toHaveBeenCalledWith(
                expect.stringContaining("JSON parse failed")
            );
            expect(queuedNew.length).toBeGreaterThan(0);
            warnSpy.mockRestore();
        });

        it("catches errors thrown during frame processing and continues to next line", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);
            const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});

            deps.isNewSession
                .mockImplementationOnce(() => {
                    throw new Error("simulated frame explosion");
                })
                .mockImplementationOnce(() => false);

            const line1 = JSON.stringify({ type: "assistant", bad: true });
            const line2 = JSON.stringify({
                type: "assistant",
                message: { role: "assistant", content: [{ type: "text", text: "after explosion" }] },
            });

            parseRecords(pipeline, line1 + "\n" + line2 + "\n");

            expect(warnSpy).toHaveBeenCalledWith(
                expect.stringContaining("line failed: simulated frame explosion")
            );
            expect(queuedNew.length).toBeGreaterThan(0);
            warnSpy.mockRestore();
        });

        it("tracks sourceLine and idLine when from is provided on empty buffer", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const sourceLineSpy = vi.spyOn(st.parser, "setSourceLine");
            const idLineSpy = vi.spyOn(st.parser, "setIdLine");

            const line1 = JSON.stringify({ type: "assistant", message: { content: [] } });
            const line2 = JSON.stringify({ type: "assistant", message: { content: [] } });

            parseRecords(pipeline, line1 + "\n" + line2 + "\n", {
                stream: "main-stream",
                gen: "gen-1",
                line: 100,
            });

            expect(sourceLineSpy).toHaveBeenCalledWith({
                stream: "main-stream",
                gen: "gen-1",
                line: 100,
            });
            expect(idLineSpy).toHaveBeenCalledWith(100, "gen-1");
            expect(sourceLineSpy).toHaveBeenCalledWith({
                stream: "main-stream",
                gen: "gen-1",
                line: 101,
            });
            expect(idLineSpy).toHaveBeenCalledWith(101, "gen-1");
            expect(sourceLineSpy).toHaveBeenLastCalledWith(null);
            expect(idLineSpy).toHaveBeenLastCalledWith(null);
        });

        it("does not track sourceLine if buffer already had leftover characters", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            st.lineBuffer = "{";
            const { deps } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const sourceLineSpy = vi.spyOn(st.parser, "setSourceLine");
            const idLineSpy = vi.spyOn(st.parser, "setIdLine");

            parseRecords(pipeline, '"type":"assistant"}\n', {
                stream: "main-stream",
                gen: "gen-1",
                line: 100,
            });

            expect(sourceLineSpy).toHaveBeenCalledWith(null);
            expect(idLineSpy).toHaveBeenCalledWith(null, "gen-1");
        });
    });

    describe("stderr handling", () => {
        it("ignores fast mode warning", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({ type: "stderr", text: "Fast mode is not available right now\n" }) + "\n"
            );

            expect(queuedNew).toHaveLength(0);
        });

        it("ignores short [WARN] stderr lines", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({ type: "stderr", text: "[WARN] short warning\n" }) + "\n"
            );

            expect(queuedNew).toHaveLength(0);
        });

        it("creates markdown node for legitimate stderr output", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({
                    type: "stderr",
                    text: "Error: connect ECONNREFUSED 127.0.0.1:8080",
                }) + "\n"
            );

            expect(queuedNew).toHaveLength(1);
            expect(queuedNew[0].type).toBe("markdown");
            expect(queuedNew[0].content).toContain("**stderr:** Error: connect ECONNREFUSED");
            expect(deps.queue.scheduleFlush).toHaveBeenCalled();
        });

        it("trims stderr whitespace and creates markdown node", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({
                    type: "stderr",
                    text: "   [CRITICAL] failed to load runtime config   \n",
                }) + "\n"
            );

            expect(queuedNew).toHaveLength(1);
            expect(queuedNew[0].content).toBe("**stderr:** [CRITICAL] failed to load runtime config");
        });

        it("creates markdown node for [WARN] stderr lines of 200 chars or longer", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const longWarn = "[WARN] " + "A".repeat(210);
            parseRecords(
                pipeline,
                JSON.stringify({
                    type: "stderr",
                    text: longWarn,
                }) + "\n"
            );

            expect(queuedNew).toHaveLength(1);
            expect(queuedNew[0].content).toContain("**stderr:** [WARN] AAAAAA");
        });
    });

    describe("system frames, sessions, and thinking headlines", () => {
        it("dispatches StreamSessionStarted when isNewSession returns true", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({ type: "system", subtype: "init", session_id: "s-123" }) + "\n"
            );

            expect(dispatchedPane).toContainEqual({ type: "StreamSessionStarted" });
        });

        it("dispatches ThinkingHeadline when headline is present", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({ type: "thinking_headline", text: "Analyzing repository layout" }) +
                    "\n"
            );

            expect(dispatchedPane).toContainEqual({
                type: "ThinkingHeadline",
                text: "Analyzing repository layout",
            });
        });
    });

    describe("token usage observation and character streaming", () => {
        it("dispatches RequestStarted on user frame with tool_result", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const userFrame = {
                type: "user",
                message: {
                    content: [{ type: "tool_result", tool_use_id: "call_1", content: "ok" }],
                },
            };

            parseRecords(pipeline, JSON.stringify(userFrame) + "\n");

            expect(dispatchedPane).toContainEqual({ type: "RequestStarted" });
        });

        it("dispatches TokensIn on message_start", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const event = {
                type: "stream_event",
                event: {
                    type: "message_start",
                    message: {
                        model: "claude-3-7-sonnet",
                        usage: { input_tokens: 100, cache_creation_input_tokens: 20, cache_read_input_tokens: 50 },
                    },
                },
            };

            parseRecords(pipeline, JSON.stringify(event) + "\n");

            expect(dispatchedPane).toContainEqual({
                type: "TokensIn",
                input: 170,
                model: "claude-3-7-sonnet",
                freshInput: 100,
                cacheCreation: 20,
                cacheRead: 50,
            });
            expect(st.lastSeenModelId).toBe("claude-3-7-sonnet");
        });

        it("deduplicates repeated TokensIn with same messageId", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const event1 = {
                type: "stream_event",
                event: {
                    type: "message_start",
                    message: {
                        id: "msg_12345",
                        model: "claude-3-7-sonnet",
                        usage: { input_tokens: 50 },
                    },
                },
            };

            const event2 = {
                type: "stream_event",
                event: {
                    type: "message_start",
                    message: {
                        id: "msg_12345",
                        model: "claude-3-7-sonnet",
                        usage: { input_tokens: 50 },
                    },
                },
            };

            parseRecords(pipeline, JSON.stringify(event1) + "\n" + JSON.stringify(event2) + "\n");

            const tokensInEvents = dispatchedPane.filter((e) => e.type === "TokensIn");
            expect(tokensInEvents).toHaveLength(1);
        });

        it("dispatches TokensOut on message_delta", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const event = {
                type: "stream_event",
                event: {
                    type: "message_delta",
                    usage: { output_tokens: 88 },
                },
            };

            parseRecords(pipeline, JSON.stringify(event) + "\n");

            expect(dispatchedPane).toContainEqual({
                type: "TokensOut",
                output: 88,
            });
        });

        it("flushes streamed characters and kind to pane", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const textDelta = {
                type: "stream_event",
                event: {
                    type: "content_block_delta",
                    delta: { type: "text_delta", text: "Hello world!" },
                },
            };

            parseRecords(pipeline, JSON.stringify(textDelta) + "\n");

            const streamEvents = dispatchedPane.filter((e) => e.type === "OutputStreamed");
            expect(streamEvents).toHaveLength(1);
            expect(streamEvents[0].chars).toBe(12);
            expect(streamEvents[0].kind).toBe("text");
            expect(st.pendingStreamedChars).toBe(0);
        });

        it("preserves pendingStreamedKind when subsequent delta carries no kind", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const textDelta = {
                type: "stream_event",
                event: {
                    type: "content_block_delta",
                    delta: { type: "text_delta", text: "word" },
                },
            };
            const nullKindDelta = {
                type: "stream_event",
                event: {
                    type: "content_block_delta",
                    delta: { type: "unknown_delta_type" },
                },
            };

            parseRecords(pipeline, JSON.stringify(textDelta) + "\n" + JSON.stringify(nullKindDelta) + "\n");

            const streamEvents = dispatchedPane.filter((e) => e.type === "OutputStreamed");
            expect(streamEvents).toHaveLength(1);
            expect(streamEvents[0].kind).toBe("text");
        });

        it("dispatches ContextWindowsReported when result frame carries reported context windows", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const resultFrame = {
                type: "result",
                modelUsage: {
                    "claude-3-7-sonnet": { contextWindow: 200_000 },
                },
            };

            parseRecords(pipeline, JSON.stringify(resultFrame) + "\n");

            expect(dispatchedPane).toContainEqual({
                type: "ContextWindowsReported",
                windows: { "claude-3-7-sonnet": 200_000 },
            });
        });

        it("dispatches ContextReported when contextReader observes context reports", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            st.contextReader = {
                observe: vi.fn(() => ({
                    tokens: 45_000,
                    model: "gemini-2-flash",
                    window: 1_000_000,
                })),
                reset: vi.fn(),
            } as any;
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(pipeline, JSON.stringify({ type: "custom_context_event" }) + "\n");

            expect(dispatchedPane).toContainEqual({
                type: "ContextReported",
                tokens: 45_000,
                model: "gemini-2-flash",
                window: 1_000_000,
            });
        });
    });

    describe("intercepted frames: compactBoundary, sessionOutcome, memoryInjected", () => {
        it("handles automatic compactBoundary: dispatches pane command and triggers memory reinjection", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane, memoryTriggerCalls, memoryCatchUpCalls } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const boundary = {
                type: "system",
                subtype: "compact_boundary",
                uuid: "bound-1",
                frameTimestamp: "2026-10-09T12:00:00Z",
                trigger: "auto" as const,
                preTokens: 180000,
                postTokens: 12000,
                durationMs: 25000,
            };

            pipeline.sink.compactBoundary(boundary, {});

            expect(dispatchedPane).toContainEqual(
                expect.objectContaining({
                    type: "CompactionBoundary",
                    trigger: "auto" as const,
                    preTokens: 180000,
                    postTokens: 12000,
                    durationMs: 25000,
                    boundaryUuid: "bound-1",
                })
            );
            expect(memoryTriggerCalls).toEqual([
                { ts: "2026-10-09T12:00:00Z", reason: "compaction", uuid: "bound-1" },
            ]);
            expect(memoryCatchUpCalls).toHaveLength(0);
        });

        it("handles manual compactBoundary: calls memory catchUp with deferIfBusy", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, memoryCatchUpCalls, memoryTriggerCalls } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const boundary = {
                type: "system",
                subtype: "compact_boundary",
                uuid: "bound-manual",
                frameTimestamp: "2026-10-09T12:00:01Z",
                trigger: "manual" as const,
                preTokens: 150000,
                postTokens: 10000,
                durationMs: 20000,
            };

            pipeline.sink.compactBoundary(boundary, {});

            expect(memoryCatchUpCalls).toEqual([
                {
                    ts: "2026-10-09T12:00:01Z",
                    reason: "compaction",
                    opts: { boundaryUuid: "bound-manual", deferIfBusy: true },
                },
            ]);
            expect(memoryTriggerCalls).toHaveLength(0);
        });

        it("returns early from compactBoundary if compactBoundary data is null", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.compactBoundary(null, {});

            expect(dispatchedPane.filter((e) => e.type === "CompactionBoundary")).toHaveLength(0);
        });

        it("fills awaitingCompactionSize on subsequent TokensIn through rawQueue", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const cardNode = { id: "compaction-card-1", type: "context_compacted", postTokens: undefined } as any;
            st.awaitingCompactionSize = cardNode;

            const nextTokensIn = {
                type: "stream_event",
                event: {
                    type: "message_start",
                    message: {
                        id: "msg_after_compaction",
                        model: "claude-3-7-sonnet",
                        usage: { input_tokens: 14000 },
                    },
                },
            };

            parseRecords(pipeline, JSON.stringify(nextTokensIn) + "\n");

            expect(st.awaitingCompactionSize).toBeNull();
            expect(deps.rawQueue.pushUpdatedNode).toHaveBeenCalledWith(
                expect.objectContaining({ id: "compaction-card-1", contextAfter: 14000 })
            );
        });

        it("demotes resumed sessionOutcome without adding node", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.sessionOutcome({
                outcome: "resumed",
                attemptedSid: "s-prev",
                actualSid: "s-prev",
                frameTimestamp: "2026-10-09T12:00:00Z",
            }, {});

            expect(queuedNew).toHaveLength(0);
        });

        it("handles fresh sessionOutcome: adds node, invalidates context, restores title if continued, triggers catchUp on idle", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            st.awaitingCompactionSize = { id: "card" } as any;
            const { deps, queuedNew, dispatchedPane, memoryCatchUpCalls } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.sessionOutcome({
                outcome: "fresh",
                attemptedSid: "s-old",
                actualSid: "s-new",
                continued: true,
                idleStart: true,
                frameTimestamp: "2026-10-09T12:00:02Z",
            }, {});

            expect(queuedNew).toHaveLength(1);
            expect(queuedNew[0].type).toBe("session_outcome");
            expect(queuedNew[0].outcome).toBe("fresh");
            expect(restoreTitleOnContinue).toHaveBeenCalledWith("block-test-1");
            expect(dispatchedPane).toContainEqual({
                type: "ContextInvalidated",
                reason: "fresh_session",
            });
            expect(st.awaitingCompactionSize).toBeNull();
            expect(memoryCatchUpCalls).toEqual([
                { ts: "2026-10-09T12:00:02Z", reason: "fresh_session", opts: { deferIfBusy: true } },
            ]);
        });

        it("handles fresh sessionOutcome when not idleStart: calls memory.trigger", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, memoryTriggerCalls } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.sessionOutcome({
                outcome: "fresh",
                attemptedSid: "s-old",
                actualSid: "s-new",
                continued: false,
                idleStart: false,
                frameTimestamp: "2026-10-09T12:00:03Z",
            }, {});

            expect(memoryTriggerCalls).toEqual([
                { ts: "2026-10-09T12:00:03Z", reason: "fresh_session", uuid: undefined },
            ]);
        });

        it("handles fresh sessionOutcome with idleStart undefined: defaults to idle", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, memoryCatchUpCalls } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.sessionOutcome({
                outcome: "fresh",
                attemptedSid: "s-old",
                actualSid: "s-new",
                continued: false,
                idleStart: undefined,
                frameTimestamp: "2026-10-09T12:00:04Z",
            }, {});

            expect(memoryCatchUpCalls).toEqual([
                { ts: "2026-10-09T12:00:04Z", reason: "fresh_session", opts: { deferIfBusy: false } },
            ]);
        });

        it("drops duplicate sessionOutcome node if already present in nodeIdSet", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const outcomeData = {
                outcome: "fresh" as const,
                attemptedSid: "s-1",
                actualSid: "s-2",
                frameTimestamp: "2026-10-09T12:00:05Z",
            };

            pipeline.sink.sessionOutcome(outcomeData, {});
            pipeline.sink.sessionOutcome(outcomeData, {});

            expect(queuedNew).toHaveLength(1);
        });

        it("queues node but skips context invalidation for non-fresh non-resumed outcome", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.sessionOutcome({
                outcome: "failed" as any,
                attemptedSid: "s-1",
                actualSid: "s-2",
                frameTimestamp: "2026-10-09T12:00:06Z",
            }, {});

            expect(queuedNew).toHaveLength(1);
            expect(queuedNew[0].outcome).toBe("failed");
            expect(dispatchedPane.filter((e) => e.type === "ContextInvalidated")).toHaveLength(0);
        });

        it("handles memoryInjected: hiding + fallback: true queues nothing and leaves id unseen for later card", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew, setMemoryHiding } = makeMockDeps();
            setMemoryHiding(true);
            const pipeline = createStreamPipeline(st, deps);

            const fallbackDelivery = {
                type: "system",
                subtype: "agentmux_memory_injected",
                id: "card-fallback-1",
                fallback: true,
                entries: [{ label: "Global Memory", source: "global", tokens: 100 }],
            };

            // While hiding, fallback card is skipped entirely and id is NOT added to nodeIdSet
            pipeline.sink.memoryInjected(fallbackDelivery);
            expect(queuedNew).toHaveLength(0);
            expect(st.nodeIdSet.has("card-fallback-1")).toBe(false);

            // Later, when unhidden, the same card id is accepted and queued
            setMemoryHiding(false);
            pipeline.sink.memoryInjected(fallbackDelivery);
            expect(queuedNew).toHaveLength(1);
            expect(queuedNew[0].id).toBe("card-fallback-1");
            expect(st.nodeIdSet.has("card-fallback-1")).toBe(true);
        });

        it("handles memoryInjected: hiding + no fallback queues the card", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew, setMemoryHiding } = makeMockDeps();
            setMemoryHiding(true);
            const pipeline = createStreamPipeline(st, deps);

            const nonFallbackDelivery = {
                type: "system",
                subtype: "agentmux_memory_injected",
                id: "card-non-fallback-1",
                entries: [{ label: "Global Memory", source: "global", tokens: 100 }],
            };

            pipeline.sink.memoryInjected(nonFallbackDelivery);
            expect(queuedNew).toHaveLength(1);
            expect(queuedNew[0].id).toBe("card-non-fallback-1");
            expect(st.nodeIdSet.has("card-non-fallback-1")).toBe(true);
        });

        it("handles memoryInjected: supersedes previous startup card, updating it with old card id", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const existingCard: ContextDeliveryNode = {
                id: "old-card-id",
                type: "context_delivery",
                reason: "startup",
                items: [],
                sizeBand: "mid",
                timestamp: 1000,
            };
            const { deps, queuedNew, queuedUpdated } = makeMockDeps({
                documentNodes: () => [existingCard],
            });
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.memoryInjected({
                type: "system",
                subtype: "agentmux_memory_injected",
                reason: "startup",
                id: "new-card-id",
                entries: [{ label: "Global Memory", source: "global", tokens: 120 }],
            });

            // Superseding updates the old card in place with its existing id
            expect(queuedNew).toHaveLength(0);
            expect(queuedUpdated).toHaveLength(1);
            expect(queuedUpdated[0].id).toBe("old-card-id");
            expect(queuedUpdated[0].type).toBe("context_delivery");
            expect(queuedUpdated[0].items).toHaveLength(1);
            expect(st.nodeIdSet.has("new-card-id")).toBe(true);
            expect(deps.queue.scheduleFlush).toHaveBeenCalled();
        });

        it("handles memoryInjected: queues as new node when there is no earlier card", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew, queuedUpdated } = makeMockDeps({
                documentNodes: () => [],
            });
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.memoryInjected({
                type: "system",
                subtype: "agentmux_memory_injected",
                reason: "startup",
                id: "first-card-id",
                entries: [{ label: "Personal Memory", source: "personal", tokens: 80 }],
            });

            expect(queuedUpdated).toHaveLength(0);
            expect(queuedNew).toHaveLength(1);
            expect(queuedNew[0].id).toBe("first-card-id");
            expect(st.nodeIdSet.has("first-card-id")).toBe(true);
            expect(deps.queue.scheduleFlush).toHaveBeenCalled();
        });

        it("handles memoryInjected: deduplicates identical node id seen previously", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            st.nodeIdSet.add("already-seen-card");
            const { deps, queuedNew, queuedUpdated } = makeMockDeps({
                documentNodes: () => [],
            });
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.memoryInjected({
                type: "system",
                subtype: "agentmux_memory_injected",
                reason: "startup",
                id: "already-seen-card",
                entries: [],
            });

            expect(queuedNew).toHaveLength(0);
            expect(queuedUpdated).toHaveLength(0);
        });

        it("handles memoryInjected: delivers fallback delivery when memory is NOT hiding", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew, setMemoryHiding } = makeMockDeps({
                documentNodes: () => [],
            });
            setMemoryHiding(false);
            const pipeline = createStreamPipeline(st, deps);

            pipeline.sink.memoryInjected({
                type: "system",
                subtype: "agentmux_memory_injected",
                id: "fallback-card",
                fallback: true,
                entries: [],
            });

            expect(queuedNew).toHaveLength(1);
            expect(queuedNew[0].id).toBe("fallback-card");
            expect(queuedNew[0].fallback).toBe(true);
        });
    });

    describe("turn lifecycle: session_end, provider_waiting, tools, and chunks", () => {
        it("handles session_end: finalizes turn, flushes queue and streamed chars, and fires deferred memory", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            st.pendingStreamedChars = 15;
            st.pendingStreamedKind = "text";

            const reinjectionNode = { id: "reinj-1", type: "context_delivery" } as any;
            const {
                deps,
                queuedNew,
                dispatchedPane,
                finalizeTurnCalls,
                memoryMaybeFireDeferredCalls,
                setSessionEndReinjectionNode,
            } = makeMockDeps();
            setSessionEndReinjectionNode(reinjectionNode);
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({
                    type: "result",
                    cost_usd: 0.05,
                    duration_ms: 4500,
                    num_turns: 3,
                    usage: { input_tokens: 500, output_tokens: 200 },
                }) + "\n"
            );

            expect(queuedNew).toContainEqual(reinjectionNode);
            expect(deps.queue.flushNow).toHaveBeenCalled();
            expect(finalizeTurnCalls).toHaveLength(1);
            expect(finalizeTurnCalls[0]).toEqual(
                expect.objectContaining({ input_tokens: 500, output_tokens: 200, duration_ms: 4500 })
            );
            expect(deps.memory.maybeFireDeferred).toHaveBeenCalledTimes(1);
            expect(st.pendingStreamedChars).toBe(0);
        });

        it("handles session_end with omitted stats by passing null to finalizeTurn", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, finalizeTurnCalls } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            vi.spyOn(st.translator, "translate").mockReturnValueOnce([{ type: "session_end" } as any]);

            parseRecords(pipeline, JSON.stringify({ raw: "end" }) + "\n");

            expect(finalizeTurnCalls).toHaveLength(1);
            expect(finalizeTurnCalls[0]).toBeNull();
        });

        it("forwards failed: true from an ACP error turn-end to finalizeTurn", () => {
            const st = createStreamState("acp", TEST_AGENT_NAME);
            const { deps } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(pipeline, JSON.stringify({ jsonrpc: "2.0", result: { stopReason: "error" } }) + "\n");

            expect(deps.finalizeTurn).toHaveBeenCalledWith({}, true);
        });

        it("handles ACP retrying marker by flushing and settling Idle without calling finalizeTurn, while attempt_error keeps working", () => {
            const st1 = createStreamState("acp", TEST_AGENT_NAME);
            const mock1 = makeMockDeps();
            const p1 = createStreamPipeline(st1, mock1.deps);
            parseRecords(
                p1,
                JSON.stringify({ jsonrpc: "2.0", id: 1, error: { code: -32603, message: "429 Too Many Requests" } }) +
                    "\n" +
                    JSON.stringify({ jsonrpc: "2.0", result: { stopReason: "retrying" } }) +
                    "\n",
            );
            expect(mock1.deps.finalizeTurn).not.toHaveBeenCalled();
            expect(mock1.deps.queue.flushNow).toHaveBeenCalled();
            expect(mock1.deps.model.dispatchPane).toHaveBeenCalledWith(
                expect.objectContaining({ type: "ReconcileTurnActive", active: false }),
            );

            const st2 = createStreamState("acp", TEST_AGENT_NAME);
            const mock2 = makeMockDeps();
            const p2 = createStreamPipeline(st2, mock2.deps);
            parseRecords(
                p2,
                JSON.stringify({ jsonrpc: "2.0", id: 1, error: { code: -32000, message: "stand-in refuses this." } }) +
                    "\n" +
                    JSON.stringify({ jsonrpc: "2.0", result: { stopReason: "attempt_error" } }) +
                    "\n",
            );
            expect(mock2.deps.finalizeTurn).not.toHaveBeenCalled();
            expect(mock2.deps.queue.flushNow).toHaveBeenCalled();
            expect(mock2.deps.model.dispatchPane).not.toHaveBeenCalledWith(
                expect.objectContaining({ type: "ReconcileTurnActive", active: false }),
            );

            const st3 = createStreamState("acp", TEST_AGENT_NAME);
            const mock3 = makeMockDeps();
            const p3 = createStreamPipeline(st3, mock3.deps);
            parseRecords(
                p3,
                JSON.stringify({ jsonrpc: "2.0", id: 77, error: { code: -32000, message: "model not allowed" } }) +
                    "\n" +
                    JSON.stringify({ jsonrpc: "2.0", result: { stopReason: "notice" } }) +
                    "\n",
            );
            expect(mock3.deps.finalizeTurn).not.toHaveBeenCalled();
            expect(mock3.deps.queue.flushNow).toHaveBeenCalled();
            expect(mock3.deps.model.dispatchPane).toHaveBeenCalledWith(
                expect.objectContaining({ type: "ReconcileTurnActive", active: false }),
            );
        });

        it("does not queue sessionEnd reinjection node twice if already in nodeIdSet", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const reinjectionNode = { id: "reinj-dup", type: "context_delivery" } as any;
            st.nodeIdSet.add("reinj-dup");

            const { deps, queuedNew, setSessionEndReinjectionNode } = makeMockDeps();
            setSessionEndReinjectionNode(reinjectionNode);
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(pipeline, JSON.stringify({ type: "result" }) + "\n");

            expect(queuedNew.filter((n) => n.id === "reinj-dup")).toHaveLength(0);
        });

        it("handles provider_waiting event: dispatches ProviderWaiting with retry details on rate_limit_event", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({
                    type: "rate_limit_event",
                    rate_limit_info: { status: "rejected" },
                    retry_after_ms: 12000,
                }) + "\n"
            );

            const waitingEvent = dispatchedPane.find((e) => e.type === "ProviderWaiting");
            expect(waitingEvent).toBeDefined();
            expect(waitingEvent).toEqual({
                type: "ProviderWaiting",
                reason: "rate_limited",
                retryAfterMs: 12000,
                at: expect.any(Number),
            });
        });

        it("handles provider_waiting with null retryAfterMs when retry_after_ms is omitted", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({
                    type: "rate_limit_event",
                    rate_limit_info: { status: "rejected" },
                }) + "\n"
            );

            const waitingEvent = dispatchedPane.find((e) => e.type === "ProviderWaiting");
            expect(waitingEvent).toBeDefined();
            expect(waitingEvent).toEqual({
                type: "ProviderWaiting",
                reason: "rate_limited",
                retryAfterMs: null,
                at: expect.any(Number),
            });
        });

        it("ignores rate_limit_event when status is not rejected", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            parseRecords(
                pipeline,
                JSON.stringify({
                    type: "rate_limit_event",
                    rate_limit_info: { status: "allowed" },
                    retry_after_ms: 5000,
                }) + "\n"
            );

            const waitingEvent = dispatchedPane.find((e) => e.type === "ProviderWaiting");
            expect(waitingEvent).toBeUndefined();
        });

        it("handles tool_call start and end", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const toolStartEvent = {
                type: "assistant",
                message: {
                    role: "assistant",
                    content: [
                        {
                            type: "tool_use",
                            id: "call_tool_1",
                            name: "Write",
                            input: { file_path: "src/index.ts", content: "export {}" },
                        },
                    ],
                },
            };

            parseRecords(pipeline, JSON.stringify(toolStartEvent) + "\n");

            const toolStart = dispatchedPane.find((e) => e.type === "ToolStart");
            expect(toolStart).toBeDefined();
            expect(toolStart.name).toBe("Write");
            expect(toolStart.id).toBe("call_tool_1");
            expect(toolStart.arg).toBe("src/index.ts");
        });

        it("handles subagent tool_call: sets parentId from parent_tool_use_id", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const subagentToolEvent = {
                type: "assistant",
                parent_tool_use_id: "parent_call_999",
                message: {
                    role: "assistant",
                    content: [
                        {
                            type: "tool_use",
                            id: "call_sub_1",
                            name: "Read",
                            input: { file_path: "package.json" },
                        },
                    ],
                },
            };

            parseRecords(pipeline, JSON.stringify(subagentToolEvent) + "\n");

            const toolStart = dispatchedPane.find((e) => e.type === "ToolStart");
            expect(toolStart).toBeDefined();
            expect(toolStart.parentId).toBe("parent_call_999");
        });

        it("handles tool_result: dispatches ToolEnd", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, dispatchedPane } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const toolResultEvent = {
                type: "user",
                message: {
                    role: "user",
                    content: [
                        {
                            type: "tool_result",
                            tool_use_id: "call_tool_1",
                            content: "File written successfully",
                        },
                    ],
                },
            };

            parseRecords(pipeline, JSON.stringify(toolResultEvent) + "\n");

            const toolEnd = dispatchedPane.find((e) => e.type === "ToolEnd");
            expect(toolEnd).toBeDefined();
            expect(toolEnd.id).toBe("call_tool_1");
        });

        it("handles tool_chunk: routes chunk through pushToolChunk", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedToolChunks } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            vi.spyOn(st.translator, "translate").mockReturnValueOnce([
                {
                    type: "tool_chunk",
                    id: "tool_live_1",
                    kind: "stdout",
                    content: "building package...\n",
                } as any,
            ]);

            parseRecords(pipeline, JSON.stringify({ raw: "chunk" }) + "\n");

            expect(queuedToolChunks).toHaveLength(1);
            expect(queuedToolChunks[0].toolId).toBe("tool_live_1");
            expect(queuedToolChunks[0].chunk.content).toBe("building package...\n");
            expect(queuedToolChunks[0].chunk.kind).toBe("stdout");
            expect(deps.queue.scheduleFlush).toHaveBeenCalled();
        });

        it("stamps receive timestamp on nodes lacking one while preserving existing timestamps", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const FAKE_NOW = 1_700_000_555_000;
            const nowSpy = vi.spyOn(Date, "now").mockReturnValue(FAKE_NOW);

            // Node 1: no timestamp property at all
            const nodeNoTs = { id: "node-no-ts", type: "markdown", content: "first" };
            // Node 2: timestamp explicitly null
            const nodeNullTs = { id: "node-null-ts", type: "markdown", content: "second", timestamp: null };
            // Node 3: node carries its own timestamp
            const nodeOwnTs = { id: "node-own-ts", type: "markdown", content: "third", timestamp: 1_234_567_890_000 };

            vi.spyOn(st.translator, "translate").mockReturnValue([
                { type: "markdown_event" } as any,
            ]);

            vi.spyOn(st.parser, "parseStreamEvent")
                .mockReturnValueOnce(nodeNoTs as any)
                .mockReturnValueOnce(nodeNullTs as any)
                .mockReturnValueOnce(nodeOwnTs as any);

            // Trigger handleStreamEvent for all three nodes
            parseRecords(pipeline, '{"raw":1}\n{"raw":2}\n{"raw":3}\n');

            expect(queuedNew).toHaveLength(3);
            // Nodes lacking timestamp get stamped with Date.now()
            expect(queuedNew[0].id).toBe("node-no-ts");
            expect(queuedNew[0].timestamp).toBe(FAKE_NOW);

            expect(queuedNew[1].id).toBe("node-null-ts");
            expect(queuedNew[1].timestamp).toBe(FAKE_NOW);

            // Node carrying its own timestamp keeps it untouched
            expect(queuedNew[2].id).toBe("node-own-ts");
            expect(queuedNew[2].timestamp).toBe(1_234_567_890_000);

            nowSpy.mockRestore();
        });
    });

    describe("frame sink node callback and deduplication", () => {
        it("queues new node and schedules flush when node id is seen for first time", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const node: DocumentNode = { id: "node-x", type: "markdown", content: "test" } as any;
            pipeline.sink.node(node, false);

            expect(queuedNew).toEqual([node]);
            expect(st.nodeIdSet.has("node-x")).toBe(true);
            expect(deps.queue.scheduleFlush).toHaveBeenCalledTimes(1);
        });

        it("drops duplicate node when update is false", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew, queuedUpdated } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const node: DocumentNode = { id: "node-x", type: "markdown", content: "test" } as any;
            pipeline.sink.node(node, false);
            pipeline.sink.node(node, false);

            expect(queuedNew).toHaveLength(1);
            expect(queuedUpdated).toHaveLength(0);
        });

        it("pushes updated node when update is true on already seen id", () => {
            const st = createStreamState("claude-stream-json", TEST_AGENT_NAME);
            const { deps, queuedNew, queuedUpdated } = makeMockDeps();
            const pipeline = createStreamPipeline(st, deps);

            const nodeV1: DocumentNode = { id: "node-x", type: "markdown", content: "v1" } as any;
            const nodeV2: DocumentNode = { id: "node-x", type: "markdown", content: "v2" } as any;

            pipeline.sink.node(nodeV1, false);
            pipeline.sink.node(nodeV2, true);

            expect(queuedNew).toHaveLength(1);
            expect(queuedUpdated).toEqual([nodeV2]);
        });
    });

    describe("multi-pane and state isolation", () => {
        it("keeps independent state between two pipeline instances simultaneously", () => {
            const stA = createStreamState("claude-stream-json", "agent-a");
            const stB = createStreamState("claude-stream-json", "agent-b");

            const mockA = makeMockDeps({ blockId: "block-a", agentName: "agent-a" });
            const mockB = makeMockDeps({ blockId: "block-b", agentName: "agent-b" });

            const pipeA = createStreamPipeline(stA, mockA.deps);
            const pipeB = createStreamPipeline(stB, mockB.deps);

            parseRecords(pipeA, '{"type":"assistant",');
            expect(stA.lineBuffer).toBe('{"type":"assistant",');
            expect(stB.lineBuffer).toBe("");

            const lineB = JSON.stringify({
                type: "assistant",
                message: { role: "assistant", content: [{ type: "text", text: "from B" }] },
            });
            parseRecords(pipeB, lineB + "\n");

            expect(mockB.queuedNew.length).toBeGreaterThan(0);
            expect(mockA.queuedNew).toHaveLength(0);

            parseRecords(
                pipeA,
                '"message":{"role":"assistant","content":[{"type":"text","text":"from A"}]}}\n'
            );
            expect(stA.lineBuffer).toBe("");
            expect(mockA.queuedNew.length).toBeGreaterThan(0);

            expect(stA.nodeIdSet).not.toBe(stB.nodeIdSet);
        });
    });
});
