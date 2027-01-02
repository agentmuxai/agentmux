// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Two small things useAgentStream does beside reading frames: noting a running tool's output (so the pane
 * can say "no output for 1m" and show a test run's progress), and checking the agent's shared transcript
 * zone for lines that no event brought.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { AgentPaneModel } from "@/app/store/agent-pane-model";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { createTestProgressTracker } from "./status/test-progress";
import { startCadencedPoll, type PollOutcome } from "./shared-zone-cadence";
import type { TranscriptCursor } from "./transcript-cursor";

/** At most this often a call's output is reported to the reducer: enough for "no output for 1m". */
const OUTPUT_NOTE_MS = 5_000;

/** The handler for a tool's live output: reports it to the reducer, and a known test runner's progress. */
export function createToolOutputNoter(model: AgentPaneModel): (toolId: string, content: string) => void {
    // A known test runner's progress, from a call's live output.
    const testProgress = new Map<string, ReturnType<typeof createTestProgressTracker>>();
    // When each call last reported output to the reducer.
    const outputNoted = new Map<string, number>();
    return (toolId, content) => {
        const now = Date.now();
        if (now - (outputNoted.get(toolId) ?? 0) >= OUTPUT_NOTE_MS) {
            if (outputNoted.size > 64) outputNoted.clear();
            outputNoted.set(toolId, now);
            model.dispatchPane({ type: "ToolOutput", id: toolId, at: now });
        }
        let track = testProgress.get(toolId);
        if (!track) {
            if (testProgress.size > 64) testProgress.clear();
            track = createTestProgressTracker();
            testProgress.set(toolId, track);
        }
        const text = track(content);
        if (text) model.dispatchPane({ type: "ToolProgress", id: toolId, text });
    };
}

/** How each pane reads its transcript up to the end, for what must not run ahead of it. */
const readers = new Map<string, () => Promise<void>>();

/** Longest a caller waits for that: a slow read holds up nothing for good. */
const READ_TO_END_MS = 5_000;

/** Resolves once pane `blockId` shows all that is written of its agent's conversation, or after a few seconds. */
export async function readTranscriptToEnd(blockId: string): Promise<void> {
    const read = readers.get(blockId);
    if (!read) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    await Promise.race([read(), new Promise<void>((resolve) => (timer = setTimeout(resolve, READ_TO_END_MS)))]);
    clearTimeout(timer);
}

/**
 * After the socket reconnects, reads what was written while it was down before anything newer is placed; also for
 * [`readTranscriptToEnd`]. `handOn` gives the cursor what the pane's inbox still keeps, so it sees every event the count
 * may cover. Returns the function that stops it.
 */
export function catchUpOnReconnect(
    blockId: string,
    filename: string,
    cursor: Pick<TranscriptCursor, "catchUp">,
    handOn: () => void,
): () => void {
    const read = () =>
        cursor.catchUp(async () => {
            const count = await RpcApi.BlockfileLineCountCommand(TabRpcClient, { block_id: blockId, filename }, { timeout: 5_000 });
            handOn();
            return count;
        });
    readers.set(blockId, read);
    const stop = onReconnectRefresh(() => void read());
    return () => {
        stop();
        if (readers.get(blockId) === read) readers.delete(blockId);
    };
}

/**
 * Lines no event brings: another block or srv instance appending to the agent's shared zone. Filled one
 * poll late, so lines this pane's own events are still bringing (and its own echoes) arrive by event
 * first. Returns the function that stops it.
 */
export function startSharedZonePoll(blockId: string, filename: string, cursor: Pick<TranscriptCursor, "position" | "observeCount">): () => void {
    let lastCount: { count: number; stream: string; gen: string } | null = null;
    return startCadencedPoll(async (): Promise<PollOutcome> => {
        const pin = cursor.position();
        if (!pin || !pin.stream.startsWith("g:") || document.hidden) return "skipped";
        const resp = await RpcApi.BlockfileLineCountCommand(TabRpcClient, { block_id: blockId, filename }, { timeout: 5_000 });
        if (!resp?.stream || !resp.gen) return "skipped";
        const same = lastCount !== null && lastCount.stream === resp.stream && lastCount.gen === resp.gen;
        if (same) cursor.observeCount(lastCount!.count, resp.stream, resp.gen);
        const still = same && lastCount!.count === resp.count;
        lastCount = { count: resp.count, stream: resp.stream, gen: resp.gen };
        return still ? "still" : "moved";
    });
}
