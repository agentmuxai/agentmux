// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for `useHistoryPagination` covering the Option E
 * agent-anchored snapshot fast-path (PR #1007 backend, this PR
 * frontend).
 *
 * The hook reads the persisted-session snapshot from the agent zone
 * `agent:<defId>:current` when `opts.definitionId` is set, falling
 * back to the per-block NDJSON ring-buffer replay when the read
 * returns no content (or when no `definitionId` is passed).
 *
 * Spec: none — the SPEC_CONTINUATION_SESSION_PERSISTENCE_2026_05_23 doc this
 * used to name was never committed. The zone layout in
 * crates/srv-core/src/backend/agent_session/mod.rs is the contract.
 */

import { createRoot, type Owner } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { sleep } from "@/util/util";

vi.mock("@/app/store/rpc-api", () => {
    const RpcApi = {
        AgentSessionReadCommand: vi.fn(),
        BlockfileLineCountCommand: vi.fn(),
        BlockfileReadRangeCommand: vi.fn(),
        BlockfileReadStateCommand: vi.fn(),
    };
    return { RpcApi };
});
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

let RpcApi: typeof import("@/app/store/rpc-api").RpcApi;

import { HISTORY_RETRY_MS, isRetriableHistoryError, OLDER_PAGE_LINES, RESTORE_WINDOW_LINES, seedContextFromHistory, useHistoryPagination } from "./useHistoryPagination";
import type { AgentPaneModel } from "@/app/store/agent-pane-model";

const makeMockModel = (): AgentPaneModel & {
    paneEvents: any[];
    docEvents: any[];
} => {
    const paneEvents: any[] = [];
    const docEvents: any[] = [];
    const m: any = {
        blockId: "blk-1",
        document: () => [],
        disposed: false,
        dispatchPane: (cmd: any) => {
            paneEvents.push(cmd);
            return [];
        },
        dispatchDoc: (cmd: any) => {
            docEvents.push(cmd);
            return [];
        },
        paneEvents,
        docEvents,
    };
    return m as AgentPaneModel & { paneEvents: any[]; docEvents: any[] };
};

let dispose: (() => void) | null = null;

const flushMicrotasks = () => sleep(0);

beforeEach(async () => {
    vi.clearAllMocks();
    ({ RpcApi } = await import("@/app/store/rpc-api"));
});

afterEach(() => {
    if (dispose) {
        dispose();
        dispose = null;
    }
});

describe("useHistoryPagination — Option E agent-anchored snapshot read", () => {
    it("reads from agent:session:read when definitionId is set, and draws none of a v1 snapshot's rows", async () => {
        const snapshot = {
            schemaVersion: 1,
            savedAt: "2026-05-23T00:00:00Z",
            highWaterMark: 5,
            historyOffset: 0,
            nodes: [
                { id: "n1", type: "user_message", text: "hello" },
                { id: "n2", type: "assistant_message", text: "hi" },
            ],
        };
        vi.mocked(RpcApi.AgentSessionReadCommand).mockResolvedValue({
            content: JSON.stringify(snapshot),
            modts: Date.now() - 3_600_000, // 1h ago
        });

        vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 0 });
        const model = makeMockModel();

        createRoot((d) => {
            dispose = d;
            useHistoryPagination({
                blockId: "blk-1",
                model,
                outputFormat: () => "claude-stream-json",
                definitionId: "def-claude",
                log: () => {},
            });
        });

        // Two microtasks: onMount + async snapshot fetch.
        await flushMicrotasks();
        await flushMicrotasks();
        await flushMicrotasks();

        expect(RpcApi.AgentSessionReadCommand).toHaveBeenCalledWith(
            {},
            { definition_id: "def-claude" },
            { timeout: 5000 },
        );

        // The state-resp from the per-block zone should NOT be invoked
        // when the agent-zone read succeeded.
        expect(RpcApi.BlockfileReadStateCommand).not.toHaveBeenCalled();

        // The transcript is read instead of the rows the snapshot embeds.
        expect(RpcApi.BlockfileLineCountCommand).toHaveBeenCalled();
        expect(model.docEvents.find((e) => e.type === "HistoryRestored")).toBeFalsy();

        // InitReady fired.
        expect(model.paneEvents.some((e) => e.type === "InitReady")).toBe(true);
    });

    it("falls through to NDJSON replay when AgentSessionRead returns no content", async () => {
        // `{}`, not `{content: null}`: both fields are
        // `skip_serializing_if = "Option::is_none"`, so the server OMITS the keys
        // rather than sending null. The generated AgentSessionReadResult says
        // `content?: string` accordingly.
        vi.mocked(RpcApi.AgentSessionReadCommand).mockResolvedValue({});
        vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 0 });

        const model = makeMockModel();
        createRoot((d) => {
            dispose = d;
            useHistoryPagination({
                blockId: "blk-1",
                model,
                outputFormat: () => "claude-stream-json",
                definitionId: "def-claude",
                log: () => {},
            });
        });

        await flushMicrotasks();
        await flushMicrotasks();
        await flushMicrotasks();

        expect(RpcApi.AgentSessionReadCommand).toHaveBeenCalled();
        // No snapshot → falls through to line-count probe.
        expect(RpcApi.BlockfileLineCountCommand).toHaveBeenCalled();
        // No HistoryRestored — only InitReady (total=0 early-exit).
        expect(model.docEvents.find((e) => e.type === "HistoryRestored")).toBeFalsy();
        expect(model.paneEvents.some((e) => e.type === "InitReady")).toBe(true);
    });

    it("opens ready but says the saved history is damaged when srv answered an empty count from the block's own copy (#125)", async () => {
        vi.mocked(RpcApi.AgentSessionReadCommand).mockResolvedValue({});
        vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 0, history_damaged: true });
        const model = makeMockModel();
        createRoot((d) => {
            dispose = d;
            useHistoryPagination({
                blockId: "blk-1",
                model,
                outputFormat: () => "claude-stream-json",
                definitionId: "def-claude",
                log: () => {},
            });
        });
        await flushMicrotasks();
        await flushMicrotasks();
        await flushMicrotasks();
        const ready = model.paneEvents.find((e) => e.type === "InitReady");
        expect(ready).toMatchObject({ type: "InitReady", historyDamaged: true });
    });

    it("skips the snapshot fast-path entirely when definitionId is unset", async () => {
        vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 0 });

        const model = makeMockModel();
        createRoot((d) => {
            dispose = d;
            useHistoryPagination({
                blockId: "blk-1",
                model,
                outputFormat: () => "claude-stream-json",
                // no definitionId
                log: () => {},
            });
        });

        await flushMicrotasks();
        await flushMicrotasks();

        // AgentSessionRead must NOT be called when the caller didn't
        // provide a definitionId — falls straight to NDJSON.
        expect(RpcApi.AgentSessionReadCommand).not.toHaveBeenCalled();
        expect(RpcApi.BlockfileLineCountCommand).toHaveBeenCalled();
    });
});

describe("useHistoryPagination — cross-block continuation restore (#1397)", () => {
    it("restores via the fast path (not NDJSON) for a v2 snapshot from a DIFFERENT block, when definitionId is set", async () => {
        const snapshot = {
            schemaVersion: 2,
            savedAt: "2026-07-21T00:00:00Z",
            highWaterMark: 5,
            sourceBlockId: "blk-OLD",
            documentState: {},
        };
        vi.mocked(RpcApi.AgentSessionReadCommand).mockResolvedValue({
            content: JSON.stringify(snapshot),
            modts: Date.now() - 3_600_000,
        });
        // BlockfileLineCountCommand resolves to the agent's global output
        // zone by this block's own agentId meta (server-side), independent
        // of the snapshot's sourceBlockId — simulate that returning the
        // full cross-block history, larger than the stored hwm.
        vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 40 });
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValue({
            lines: ['{"type":"user","message":{"content":[{"type":"text","text":"hi"}]}}'],
            total: 40,
        });

        const model = makeMockModel();
        let hook!: ReturnType<typeof useHistoryPagination>;
        createRoot((d) => {
            dispose = d;
            hook = useHistoryPagination({
                blockId: "blk-NEW",
                model,
                outputFormat: () => "claude-stream-json",
                definitionId: "def-claude",
                log: () => {},
            });
        });

        await flushMicrotasks();
        await flushMicrotasks();
        await flushMicrotasks();

        // A successful cross-block restore must NOT permanently suppress
        // future snapshot writes from this pane (reagent P1) — its live
        // state now correctly reflects the full history via the global
        // zone, so it's safe (and expected) to keep persisting from here.
        expect(hook.snapshotIsForeignBlock()).toBe(false);

        // Fast path taken: line-count widening + range read scoped to THIS
        // (new) block, not a fall-through to legacy NDJSON replay.
        expect(RpcApi.BlockfileLineCountCommand).toHaveBeenCalledWith(
            {},
            { block_id: "blk-NEW", filename: "output" },
            { timeout: 5000 },
        );
        expect(RpcApi.BlockfileReadRangeCommand).toHaveBeenCalledWith(
            {},
            expect.objectContaining({ block_id: "blk-NEW", filename: "output" }),
            { timeout: 30_000 },
        );
        const restored = model.docEvents.find((e) => e.type === "HistoryRestored");
        expect(restored).toBeTruthy();
        expect(restored.fromSnapshot).toBe(true);
        expect(model.paneEvents.some((e) => e.type === "InitReady")).toBe(true);
    });

    it("still falls back to NDJSON replay for a cross-block v2 snapshot when no definitionId is available", async () => {
        // No definitionId passed below, so AgentSessionReadCommand's own
        // gate (opts.definitionId) is never reached — assert the hook falls
        // straight to the legacy line-count probe, same as the existing
        // "skips the snapshot fast-path entirely" case above. A cross-block
        // v2 snapshot has no way to resolve the global zone without a
        // definitionId to key it, so this path is unchanged by #1397's fix.
        vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 0 });

        const model = makeMockModel();
        createRoot((d) => {
            dispose = d;
            useHistoryPagination({
                blockId: "blk-NEW",
                model,
                outputFormat: () => "claude-stream-json",
                // no definitionId
                log: () => {},
            });
        });

        await flushMicrotasks();
        await flushMicrotasks();

        expect(RpcApi.AgentSessionReadCommand).not.toHaveBeenCalled();
        expect(RpcApi.BlockfileLineCountCommand).toHaveBeenCalled();
        expect(model.docEvents.find((e) => e.type === "HistoryRestored")).toBeFalsy();
    });

    it("still widens a stale highWaterMark for an agent-anchored (sourceBlockId=\"\") v2 snapshot reopened on the SAME block (reagent P1 regression)", async () => {
        // Regression guard: an earlier version of the #1397 fix computed
        // `needsHwmWidening` as `!sourceMatchesThisBlock`, which treats
        // sourceBlockId==="" (agent-anchored) as "matches this block" and
        // skipped the live line-count widening probe entirely for that
        // case — silently reintroducing a stale-highWaterMark cap on the
        // pre-existing, common same-block-reopen-after-agent-anchored-write
        // path this hook already handled correctly before #1397.
        const snapshot = {
            schemaVersion: 2,
            savedAt: "2026-07-22T00:00:00Z",
            highWaterMark: 5, // stale — real global-zone total is larger
            sourceBlockId: "", // agent-anchored, not tied to one block
            documentState: {},
        };
        vi.mocked(RpcApi.AgentSessionReadCommand).mockResolvedValue({
            content: JSON.stringify(snapshot),
            modts: Date.now() - 3_600_000,
        });
        vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 500 });
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValue({
            lines: ['{"type":"user","message":{"content":[{"type":"text","text":"hi"}]}}'],
            total: 500,
        });

        const model = makeMockModel();
        createRoot((d) => {
            dispose = d;
            useHistoryPagination({
                blockId: "blk-1", // SAME block the snapshot's read is scoped to
                model,
                outputFormat: () => "claude-stream-json",
                definitionId: "def-claude",
                log: () => {},
            });
        });

        await flushMicrotasks();
        await flushMicrotasks();
        await flushMicrotasks();

        // The widening probe must still fire — the stale hwm=5 must NOT be
        // trusted as-is when the snapshot is agent-anchored, even though
        // this pane's own blockId matches where the read is scoped.
        expect(RpcApi.BlockfileLineCountCommand).toHaveBeenCalledWith(
            {},
            { block_id: "blk-1", filename: "output" },
            { timeout: 5000 },
        );
        // The widened count (500), not the stale stored hwm (5), must drive
        // the range read's limit.
        expect(RpcApi.BlockfileReadRangeCommand).toHaveBeenCalledWith(
            {},
            expect.objectContaining({ block_id: "blk-1", filename: "output", limit: 500 }),
            { timeout: 30_000 },
        );
    });
});

describe("useHistoryPagination — restore only the live feed's turns (SPEC_AGENT_OPEN_LATENCY §4.5)", () => {
    // A transcript 1,000 lines longer than the restore window, so the window starts at line 1,000.
    const HWM = RESTORE_WINDOW_LINES + 1000;
    const sameBlockV2 = () => {
        vi.mocked(RpcApi.AgentSessionReadCommand).mockResolvedValue({
            content: JSON.stringify({
                schemaVersion: 2,
                savedAt: "2026-09-27T00:00:00Z",
                highWaterMark: HWM,
                sourceBlockId: "blk-1",
                documentState: {},
            }),
            modts: Date.now() - 60_000,
        });
    };
    const mount = (restoreTurns?: () => number | undefined, restoreBytes?: () => number | undefined) => {
        const model = makeMockModel();
        const pins: any[] = [];
        let hook!: ReturnType<typeof useHistoryPagination>;
        createRoot((d) => {
            dispose = d;
            hook = useHistoryPagination({
                blockId: "blk-1",
                model,
                outputFormat: () => "claude-stream-json",
                definitionId: "def-claude",
                log: () => {},
                transcriptSettle: { settle: (pin: any) => pins.push(pin) } as any,
                restoreTurns,
                restoreBytes,
            });
        });
        return { model, pins, hook: () => hook };
    };
    const flush = async () => {
        for (let i = 0; i < 4; i++) await flushMicrotasks();
    };

    it("asks for the last turns and continues from where they start", async () => {
        sameBlockV2();
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValue({
            lines: ['{"type":"user","message":{"content":"latest"}}'],
            total: HWM,
            offset: HWM - 1,
            stream: "b:blk-1",
            gen: "g1",
        });
        const { pins, hook } = mount(() => 7);
        await flush();
        expect(RpcApi.BlockfileReadRangeCommand).toHaveBeenCalledWith(
            {},
            expect.objectContaining({ offset: 1000, limit: RESTORE_WINDOW_LINES, tail_turns: 7 }),
            { timeout: 30_000 },
        );
        // The live cursor resumes after the returned lines, contiguous from
        // their start, and load-older pages back from there.
        expect(pins).toEqual([{ stream: "b:blk-1", gen: "g1", next: HWM }]);
        expect(hook().historyOffset()).toBe(HWM - 1);
    });

    // SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13.md §2: each page used to be
    // parsed with ids counted from 0, so an older page's messages collided
    // with the restored window's and HistoryLoaded dropped them.
    it("an older page's messages get their own line-based ids, so none collide with the restored window", async () => {
        sameBlockV2();
        const text = (content: string) => JSON.stringify({ type: "text", content });
        vi.mocked(RpcApi.BlockfileReadRangeCommand)
            .mockResolvedValueOnce({ lines: [text("NEW-1"), text("NEW-2")], total: HWM, offset: HWM - 2 })
            .mockResolvedValueOnce({ lines: ['{"type":"user","message":{"content":"OLD-1"}}', text("OLD-2")], total: HWM, offset: HWM - 2 - OLDER_PAGE_LINES });
        const { model, hook } = mount(() => 7);
        await flush();
        await hook().loadOlder();
        const restored = model.docEvents.find((e) => e.type === "HistoryRestored").nodes.map((n: any) => n.id);
        const older = model.docEvents.find((e) => e.type === "HistoryLoaded").nodes.map((n: any) => n.id);
        expect(restored).toEqual([`node_L${HWM - 2}_0`]);
        // The page starts at a turn's start, as a scroll up does.
        expect(older[0]).toMatch(new RegExp(`_L${HWM - 2 - OLDER_PAGE_LINES}_\\d+$`));
        expect(older.filter((id: string) => restored.includes(id))).toEqual([]);
    });

    it("an older srv that ignores tail_turns returns the window, and that's where it starts", async () => {
        sameBlockV2();
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValue({
            lines: Array.from({ length: RESTORE_WINDOW_LINES }, () => "{}"),
            total: HWM,
            stream: "b:blk-1",
            gen: "g1",
        });
        const { pins, hook } = mount(() => 7);
        // One flush is not always enough for the restore chain to reach the
        // settle latch; wait for the pin instead of counting microtasks.
        await vi.waitFor(() => expect(pins).toEqual([{ stream: "b:blk-1", gen: "g1", next: HWM }]));
        expect(hook().historyOffset()).toBe(1000);
    });

    it("without restoreTurns (live feed off, not Claude) the request has no tail_turns", async () => {
        sameBlockV2();
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValue({ lines: [], total: 6000 });
        mount(() => undefined);
        await flush();
        const [, data] = vi.mocked(RpcApi.BlockfileReadRangeCommand).mock.calls[0];
        expect(data).not.toHaveProperty("tail_turns");
        expect(data).not.toHaveProperty("tail_bytes");
    });

    it("asks for the feed's bytes and continues from where the trimmed lines start", async () => {
        sameBlockV2();
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValue({
            lines: ["{}", "{}"],
            total: HWM,
            offset: HWM - 2,
            stream: "b:blk-1",
            gen: "g1",
        });
        const { pins, hook } = mount(undefined, () => 1_000_000);
        await flush();
        const [, data] = vi.mocked(RpcApi.BlockfileReadRangeCommand).mock.calls[0];
        expect(data).toEqual(expect.objectContaining({ offset: 1000, limit: RESTORE_WINDOW_LINES, tail_bytes: 1_000_000 }));
        expect(data).not.toHaveProperty("tail_turns");
        expect(pins).toEqual([{ stream: "b:blk-1", gen: "g1", next: HWM }]);
        expect(hook().historyOffset()).toBe(HWM - 2);
    });

    it("sends both limits when both are set", async () => {
        sameBlockV2();
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValue({ lines: [], total: HWM });
        mount(() => 3, () => 500_000);
        await flush();
        const [, data] = vi.mocked(RpcApi.BlockfileReadRangeCommand).mock.calls[0];
        expect(data).toEqual(expect.objectContaining({ tail_turns: 3, tail_bytes: 500_000 }));
    });
});

describe("useHistoryPagination — read sizes stay within srv's per-read cap", () => {
    it("never asks for more lines than blockfile:read_range returns (10,000)", () => {
        // A larger window would come back as its OLDEST 10,000 lines, dropping
        // the newest — crates/srv/src/server/app_api/blockfile.rs (`limit.min(10_000)`).
        expect(RESTORE_WINDOW_LINES).toBeLessThanOrEqual(10_000);
        expect(OLDER_PAGE_LINES).toBeLessThanOrEqual(10_000);
    });
});

// docs/reports/REPORT_AGENT_PANE_CONTEXT_METER_2026_10_05.md: the mount-time
// seed is the main agent's last call, never a `result`'s turn total.
describe("useHistoryPagination — context meter seed", () => {
    const call = (id: string, cacheRead: number) =>
        JSON.stringify({
            type: "stream_event",
            event: {
                type: "message_start",
                message: { id, model: "claude-sonnet-5-5", usage: { input_tokens: 1, cache_read_input_tokens: cacheRead } },
            },
        });
    // A long autonomous turn: 60 calls at ~300K. Its result sums them to ~18M.
    const turn = [
        ...Array.from({ length: 60 }, (_, i) => call(`msg_${i}`, 290_000 + i * 100)),
        JSON.stringify({
            type: "result",
            subtype: "success",
            num_turns: 60,
            usage: { input_tokens: 60, cache_read_input_tokens: 17_577_000, output_tokens: 9_000 },
            modelUsage: { "claude-sonnet-5-5": { contextWindow: 1_000_000 } },
        }),
    ];

    it("NDJSON replay seeds the last call's prompt and the reported window, not the 18M turn total", async () => {
        vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: turn.length });
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockResolvedValue({
            lines: turn,
            stamps: turn.map((_, i) => 1_790_000_000_000 + i),
            total: turn.length,
            offset: 0,
        });
        const model = makeMockModel();
        createRoot((d) => {
            dispose = d;
            useHistoryPagination({ blockId: "blk-1", model, outputFormat: () => "claude-stream-json", log: () => {} });
        });
        for (let i = 0; i < 5; i++) await flushMicrotasks();

        const seeds = model.paneEvents.filter((e) => e.type === "ReconcileContextFromHistory");
        expect(seeds).toEqual([
            {
                type: "ReconcileContextFromHistory",
                tokens: 290_000 + 59 * 100 + 1,
                model: "claude-sonnet-5-5",
                at: 1_790_000_000_059,
                reportedWindows: { "claude-sonnet-5-5": 1_000_000 },
            },
        ]);
    });
});

describe("seedContextFromHistory", () => {
    const recorder = () => {
        const sent: any[] = [];
        return { sent, model: { dispatchPane: (cmd: any) => { sent.push(cmd); return []; } } };
    };

    it("dispatches nothing when the window has neither a call nor a reported window", () => {
        const { sent, model } = recorder();
        seedContextFromHistory(model as any, { lastContext: null, reportedContextWindows: {} });
        expect(sent).toEqual([]);
    });

    it("records reported windows on their own when the window holds no call — through the reconcile, so they merge under live ones", () => {
        const { sent, model } = recorder();
        seedContextFromHistory(model as any, { lastContext: null, reportedContextWindows: { m: 200_000 } });
        expect(sent).toEqual([
            { type: "ReconcileContextFromHistory", tokens: null, model: null, at: null, reportedWindows: { m: 200_000 } },
        ]);
    });

    it("dispatches nothing for a window with neither a call nor a reported window", () => {
        const { sent, model } = recorder();
        seedContextFromHistory(model as any, { lastContext: null, reportedContextWindows: {} });
        expect(sent).toEqual([]);
    });

    it("seeds the call with no reported windows as null", () => {
        const { sent, model } = recorder();
        seedContextFromHistory(model as any, {
            lastContext: { tokens: 5, model: null, at: null },
            reportedContextWindows: {},
        });
        expect(sent).toEqual([{ type: "ReconcileContextFromHistory", tokens: 5, model: null, at: null, reportedWindows: null }]);
    });
});


describe("useHistoryPagination: a history read srv can't serve yet", () => {
    const mount = (model: ReturnType<typeof makeMockModel>) =>
        createRoot((d) => {
            dispose = d;
            useHistoryPagination({ blockId: "blk-1", model, outputFormat: () => "claude-stream-json", log: () => {} });
        });
    const kinds = (model: ReturnType<typeof makeMockModel>) =>
        model.paneEvents.map((e) => e.type).filter((t) => t === "InitReady" || t === "InitFailed");

    it("knows which failures are worth another try", () => {
        expect(isRetriableHistoryError("blockfile:read_range: the transcript index for b1 is unavailable right now; retry")).toBe(true);
        expect(isRetriableHistoryError("rpc timed out after 15000 ms")).toBe(true);
        expect(isRetriableHistoryError("no such block")).toBe(false);
    });

    it("tries again after a 'retry' answer and loads the history", async () => {
        vi.useFakeTimers();
        try {
            vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 2 } as any);
            vi.mocked(RpcApi.BlockfileReadRangeCommand)
                .mockRejectedValueOnce(new Error("the transcript index for blk-1 is unavailable right now; retry"))
                .mockResolvedValue({ lines: ['{"type":"user","message":{"content":"hi"}}'], total: 2 } as any);
            const model = makeMockModel();
            mount(model);
            await vi.advanceTimersByTimeAsync(0);
            expect(kinds(model)).toEqual([]);
            await vi.advanceTimersByTimeAsync(HISTORY_RETRY_MS[0]);
            expect(RpcApi.BlockfileReadRangeCommand).toHaveBeenCalledTimes(2);
            expect(kinds(model)).toEqual(["InitReady"]);
        } finally {
            vi.useRealTimers();
        }
    });

    it("gives up after its tries and reports the failure, so the pane can say so", async () => {
        vi.useFakeTimers();
        try {
            vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 2 } as any);
            vi.mocked(RpcApi.BlockfileReadRangeCommand).mockRejectedValue(new Error("unavailable right now; retry"));
            const model = makeMockModel();
            mount(model);
            for (const wait of HISTORY_RETRY_MS) await vi.advanceTimersByTimeAsync(wait);
            await vi.advanceTimersByTimeAsync(0);
            expect(RpcApi.BlockfileReadRangeCommand).toHaveBeenCalledTimes(HISTORY_RETRY_MS.length + 1);
            expect(kinds(model)).toEqual(["InitFailed"]);
        } finally {
            vi.useRealTimers();
        }
    });

    it("reports a failure that isn't worth retrying at once", async () => {
        vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: 2 } as any);
        vi.mocked(RpcApi.BlockfileReadRangeCommand).mockRejectedValue(new Error("no such block"));
        const model = makeMockModel();
        mount(model);
        await flushMicrotasks();
        await flushMicrotasks();
        await flushMicrotasks();
        expect(RpcApi.BlockfileReadRangeCommand).toHaveBeenCalledTimes(1);
        expect(kinds(model)).toEqual(["InitFailed"]);
    });
});
