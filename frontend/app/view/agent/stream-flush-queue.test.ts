// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Coverage for `flushNow()` — the synchronous flush added for the
 * session_end path (turn-tail flush race: the turn's own trailing document
 * nodes must land BEFORE TurnEnd settles the phase, or the reducer's
 * StreamFlushObserved re-promotion reads them as a new round and the pane
 * sticks on a false "Working…" after the turn genuinely ended). No test
 * file existed for this module before.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RpcApi } from "@/app/store/rpc-api";
import { createStreamFlushQueue } from "./stream-flush-queue";
import type { DocumentNode, ToolNode } from "../../agent-model/types";

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        DockNodeStatusCommand: vi.fn().mockResolvedValue(undefined),
        BackgroundTaskCompletionCommand: vi.fn().mockResolvedValue(undefined),
        AmbientNarrateCommand: vi.fn().mockResolvedValue(undefined),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

type Dispatched = { kind: "doc" | "pane"; command: any };

function makeModel() {
    const dispatched: Dispatched[] = [];
    const model = {
        blockId: "block-1",
        dispatchDoc: (command: any) => { dispatched.push({ kind: "doc", command }); },
        dispatchPane: (command: any) => { dispatched.push({ kind: "pane", command }); },
    };
    return { model: model as any, dispatched };
}

const textNode = (id: string): DocumentNode => ({ type: "markdown", id, content: "hi" }) as DocumentNode;

describe("StreamFlushQueue.flushNow", () => {
    let rafQueue: FrameRequestCallback[];

    beforeEach(() => {
        rafQueue = [];
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
            rafQueue.push(cb);
            return rafQueue.length;
        });
        vi.stubGlobal("cancelAnimationFrame", (id: number) => {
            rafQueue[id - 1] = () => {};
        });
    });

    afterEach(() => vi.unstubAllGlobals());

    function flushRaf() {
        const pending = rafQueue;
        rafQueue = [];
        for (const cb of pending) cb(0);
    }

    it("flushes pending nodes synchronously, without waiting for the RAF", () => {
        const { model, dispatched } = makeModel();
        const q = createStreamFlushQueue(model);

        q.pushNewNode(textNode("n1"));
        q.scheduleFlush();
        expect(dispatched).toHaveLength(0); // still queued behind the RAF

        q.flushNow();

        const kinds = dispatched.map((d) => d.command.type);
        expect(kinds).toContain("StreamFlush");
        expect(kinds).toContain("StreamFlushObserved");
        const flush = dispatched.find((d) => d.command.type === "StreamFlush")!;
        expect(flush.command.newNodes.map((n: DocumentNode) => n.id)).toEqual(["n1"]);
    });

    describe("start-up rows", () => {
        const notice = (id: string): DocumentNode => ({ type: "cli_notice", id, kind: "container_start", startState: "ready" }) as unknown as DocumentNode;
        const flushedRelevance = (phase: string | undefined, nodes: DocumentNode[]) => {
            const { model, dispatched } = makeModel();
            if (phase) model.state = { turnPhase: { kind: phase } };
            const q = createStreamFlushQueue(model);
            for (const n of nodes) q.pushNewNode(n);
            q.flushNow();
            return dispatched.find((d) => d.command.type === "StreamFlushObserved")!.command.turnRelevant;
        };

        it("do not make an idle pane look busy", () => {
            expect(flushedRelevance("Idle", [notice("n1")])).toBe(false);
            expect(flushedRelevance("Disconnected", [notice("n1")])).toBe(false);
            expect(flushedRelevance("Done", [notice("n1")])).toBe(false);
        });

        it("still count while a turn waits on them, or when the phase is not known", () => {
            expect(flushedRelevance("Submitting", [notice("n1")])).toBe(true);
            expect(flushedRelevance("Streaming", [notice("n1")])).toBe(true);
            expect(flushedRelevance(undefined, [notice("n1")])).toBe(true);
        });

        it("never hide what the model wrote alongside them", () => {
            expect(flushedRelevance("Idle", [notice("n1"), textNode("n2")])).toBe(true);
        });
    });

    describe("inline error rows (refused start)", () => {
        const errorNode = (id: string): DocumentNode =>
            ({ type: "agent_error", id, code: 0, message: "[AgentMux] Cannot start: Vault key missing" }) as DocumentNode;
        const flushedRelevance = (phase: string | undefined, nodes: DocumentNode[]) => {
            const { model, dispatched } = makeModel();
            if (phase) model.state = { turnPhase: { kind: phase } };
            const q = createStreamFlushQueue(model);
            for (const n of nodes) q.pushNewNode(n);
            q.flushNow();
            return {
                turnRelevant: dispatched.find((d) => d.command.type === "StreamFlushObserved")!.command.turnRelevant,
                addedIds: dispatched.find((d) => d.command.type === "StreamFlush")!.command.newNodes.map((n: DocumentNode) => n.id),
            };
        };

        it("render the refusal without promoting an idle or settled pane back to Working", () => {
            for (const phase of ["Idle", "Disconnected", "Done"]) {
                const res = flushedRelevance(phase, [errorNode("e1")]);
                expect(res.addedIds).toEqual(["e1"]);
                expect(res.turnRelevant, `phase=${phase}`).toBe(false);
            }
        });

        it("never hide real model output flushed in the same batch", () => {
            expect(flushedRelevance("Idle", [errorNode("e1"), textNode("n2")]).turnRelevant).toBe(true);
        });
    });

    // The sender's copy of a held message arrives when it is delivered, long after its turn: the pane showed "Working…"
    // with no turn running, and the next typed message stayed queued.
    it("a row AgentMux writes on its own never starts Working; a message to this agent does", () => {
        const startsWork = (node: object, phase: string) => {
            const { model, dispatched } = makeModel();
            model.state = { turnPhase: { kind: phase } };
            const q = createStreamFlushQueue(model);
            q.pushNewNode({ id: "n1", ...node } as DocumentNode);
            q.flushNow();
            return dispatched.find((d) => d.command.type === "StreamFlushObserved")!.command.turnRelevant;
        };

        for (const phase of ["Idle", "Disconnected", "Done"]) {
            expect(startsWork({ type: "jekt_message", direction: "outgoing" }, phase), `sent copy, ${phase}`).toBe(false);
            expect(startsWork({ type: "session_outcome", outcome: "fresh" }, phase), `resume line, ${phase}`).toBe(false);
            const card = (reason: string, kind: string) => ({ type: "context_delivery", reason, items: [{ kind }] });
            expect(startsWork(card("compaction", "personal_memory"), phase), `memory card, ${phase}`).toBe(false);
            expect(startsWork(card("compaction", "compaction_summary"), phase), `CLI summary, ${phase}`).toBe(true);
            expect(startsWork(card("command", "command_output"), phase), `CLI command output, ${phase}`).toBe(true);
            expect(startsWork({ type: "jekt_message", direction: "incoming" }, phase), `jekt received, ${phase}`).toBe(true);
        }
    });

    it("lists the new nodes queued until they are flushed", () => {
        const { model } = makeModel();
        const q = createStreamFlushQueue(model);

        q.pushNewNode(textNode("n1"));
        expect(q.pendingNewNodes().map((n) => n.id)).toEqual(["n1"]);
        q.flushNow();
        expect(q.pendingNewNodes()).toEqual([]);
    });

    it("the armed RAF does not double-dispatch after flushNow", () => {
        const { model, dispatched } = makeModel();
        const q = createStreamFlushQueue(model);

        q.pushNewNode(textNode("n1"));
        q.scheduleFlush();
        q.flushNow();
        const countAfterFlushNow = dispatched.length;

        flushRaf();

        // No second StreamFlush/StreamFlushObserved — a duplicate (even an
        // empty one) landing after TurnEnd would re-promote Done → Streaming,
        // the exact bug flushNow exists to prevent.
        expect(dispatched).toHaveLength(countAfterFlushNow);
    });

    it("is a no-op with nothing pending (never dispatches an empty StreamFlushObserved)", () => {
        const { model, dispatched } = makeModel();
        const q = createStreamFlushQueue(model);

        q.flushNow();

        expect(dispatched).toHaveLength(0);
    });

    it("a later scheduleFlush with new content still flushes normally (genuine next round unaffected)", () => {
        const { model, dispatched } = makeModel();
        const q = createStreamFlushQueue(model);

        q.pushNewNode(textNode("n1"));
        q.flushNow();
        const afterFirst = dispatched.length;

        q.pushNewNode(textNode("n2"));
        q.scheduleFlush();
        flushRaf();

        expect(dispatched.length).toBeGreaterThan(afterFirst);
        const flushes = dispatched.filter((d) => d.command.type === "StreamFlush");
        expect(flushes[1].command.newNodes.map((n: DocumentNode) => n.id)).toEqual(["n2"]);
    });

    it("issue #2518: pushDockNodeStatus forwards run_in_background so muxspect dock can tell a background launch's 'success' apart from an ordinary finished call's", () => {
        const { model } = makeModel();
        const q = createStreamFlushQueue(model);

        const bgBash: ToolNode = {
            type: "tool",
            id: "toolu_bg",
            tool: "Bash",
            status: "success",
            params: { command: "task dev", run_in_background: true },
            // Must be the acceptance message, not just the params flag
            // (codex P2 / reagent P1 on PR #2520) — isAcceptedBackgroundLaunch
            // checks this, not the raw flag alone.
            result: { stdout: "Command running in background with ID: b12345. Output is being written to: …", stderr: "", exitCode: 0 },
            collapsed: false,
            summary: "",
            timestamp: 1000,
        };
        q.pushNewNode(bgBash);

        const calls = vi.mocked(RpcApi.DockNodeStatusCommand).mock.calls;
        const call = calls.find(([, data]) => data.node_id === "toolu_bg");
        expect(call?.[1].run_in_background).toBe(true);

        // An ordinary Bash call (no run_in_background) sends undefined, not
        // false — the server-side field stays absent (skip_serializing_if)
        // rather than misleadingly asserting "definitely not background."
        const fgBash: ToolNode = { ...bgBash, id: "toolu_fg", params: { command: "ls" } };
        q.pushNewNode(fgBash);
        const fgCall = calls.find(([, data]) => data.node_id === "toolu_fg");
        expect(fgCall?.[1].run_in_background).toBeUndefined();
    });

    it("codex P2 / reagent P1 on PR #2520: a run_in_background: true call that finished synchronously (never actually detached) sends undefined, not true — the raw params flag alone is NOT the signal", () => {
        const { model } = makeModel();
        const q = createStreamFlushQueue(model);

        const fastFinish: ToolNode = {
            type: "tool",
            id: "toolu_fast",
            tool: "Bash",
            status: "success",
            params: { command: "du -sh .cargo", run_in_background: true },
            // The harness's own real output, not the acceptance message —
            // issue #2518's own majority case (11 of 17 in that session).
            result: { stdout: "<exited 0 in 13.38s>\n707M    .cargo", stderr: "", exitCode: 0 },
            collapsed: false,
            summary: "",
            timestamp: 1000,
        };
        q.pushNewNode(fastFinish);

        const calls = vi.mocked(RpcApi.DockNodeStatusCommand).mock.calls;
        const call = calls.find(([, data]) => data.node_id === "toolu_fast");
        expect(call?.[1].run_in_background).toBeUndefined();
    });

    it("a <task-notification> user_message pushes BackgroundTaskCompletionCommand keyed on the originating tool-use-id, not the message's own id", () => {
        const { model } = makeModel();
        const q = createStreamFlushQueue(model);

        const notification: DocumentNode = {
            type: "user_message",
            id: "msg-notif-1",
            message:
                "<task-notification><task-id>bdgc1</task-id><tool-use-id>toolu_bg</tool-use-id>" +
                "<status>completed</status><summary>done</summary></task-notification>",
            timestamp: 5000,
        } as DocumentNode;
        q.pushNewNode(notification);

        const calls = vi.mocked(RpcApi.BackgroundTaskCompletionCommand).mock.calls;
        const call = calls.find(([, data]) => data.node_id === "toolu_bg");
        expect(call).toBeDefined();
        expect(call?.[1]).toMatchObject({ blockid: "block-1", node_id: "toolu_bg", status: "done", timestamp: 5000 });
        // Must never be pushed through DockNodeStatusCommand — that would
        // blank the original tool node's run_in_background/tool_name via
        // push_delta's full-overwrite semantics (the #2520 bug class).
        const dockCalls = vi.mocked(RpcApi.DockNodeStatusCommand).mock.calls;
        expect(dockCalls.find(([, data]) => data.node_id === "toolu_bg" && data.status === "done")).toBeUndefined();
    });

    it("maps <status>failed</status> to 'error' and an unrecognized/missing status to 'stopped'", () => {
        const { model } = makeModel();
        const q = createStreamFlushQueue(model);

        q.pushNewNode({
            type: "user_message",
            id: "msg-notif-2",
            message: "<task-notification><tool-use-id>toolu_failed</tool-use-id><status>failed</status></task-notification>",
            timestamp: 1,
        } as DocumentNode);
        q.pushNewNode({
            type: "user_message",
            id: "msg-notif-3",
            message: "<task-notification><tool-use-id>toolu_unknown</tool-use-id><status>weird</status></task-notification>",
            timestamp: 1,
        } as DocumentNode);

        const calls = vi.mocked(RpcApi.BackgroundTaskCompletionCommand).mock.calls;
        expect(calls.find(([, d]) => d.node_id === "toolu_failed")?.[1].status).toBe("error");
        expect(calls.find(([, d]) => d.node_id === "toolu_unknown")?.[1].status).toBe("stopped");
    });

    it("an ordinary user_message with no <task-notification> pushes nothing", () => {
        const { model } = makeModel();
        const q = createStreamFlushQueue(model);

        q.pushNewNode({ type: "user_message", id: "msg-plain", message: "just chatting", timestamp: 424_242 } as DocumentNode);

        const calls = vi.mocked(RpcApi.BackgroundTaskCompletionCommand).mock.calls;
        expect(calls.find(([, d]) => d.timestamp === 424_242)).toBeUndefined();
    });
});

const bgNode = (): ToolNode => ({
    type: "tool", id: "toolu_bg_n", tool: "Bash", status: "success",
    params: { command: "task dev", run_in_background: true },
    result: { stdout: "Command running in background with ID: b999. Output is being written to: x", stderr: "", exitCode: 0 },
    collapsed: false, summary: "", timestamp: 1000,
});

const fastFinishNode = (): ToolNode => ({
    type: "tool", id: "toolu_fast_n", tool: "Bash", status: "success",
    params: { command: "du -sh .cargo", run_in_background: true },
    result: { stdout: "<exited 0 in 13.38s>\n707M    .cargo", stderr: "", exitCode: 0 },
    collapsed: false, summary: "", timestamp: 1000,
});

describe("ambient narration trigger", () => {
    beforeEach(() => {
        (RpcApi.AmbientNarrateCommand as any).mockClear();
    });

    it("narrates a genuinely accepted background launch, keyed on the node id", () => {
        const { model } = makeModel();
        const q = createStreamFlushQueue(model);
        q.pushNewNode(bgNode());
        q.flushNow();

        expect(RpcApi.AmbientNarrateCommand).toHaveBeenCalledTimes(1);
        const arg = (RpcApi.AmbientNarrateCommand as any).mock.calls[0][1];
        expect(arg.kind).toBe("background_task");
        expect(arg.blockid).toBe("block-1");
        // The command text is the whole point — the backend has tool_name but
        // not this, which is why the trigger lives on the renderer side.
        expect(arg.context).toContain("task dev");
        // Dedupe is per narrated event: a node can be re-observed.
        expect(arg.dedupe_key).toBeTruthy();
    });

    it("does NOT narrate a call that merely requested backgrounding and finished synchronously", () => {
        // Same distinction the dock column draws (#2518: 11 of 17 in its own
        // session were fast-finishers). Narrating those would be wrong AND
        // would buy a model call each.
        const { model } = makeModel();
        const q = createStreamFlushQueue(model);
        q.pushNewNode(fastFinishNode());
        q.flushNow();

        expect(RpcApi.AmbientNarrateCommand).not.toHaveBeenCalled();
    });
});
