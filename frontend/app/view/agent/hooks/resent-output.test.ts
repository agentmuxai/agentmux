// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A window that reconnects asks for its subscriptions again, and srv answers with the output events it kept, oldest
 * first. The ones the pane already had are not drawn a second time.
 */

import { createRoot } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ShellStatusCommand: () => new Promise(() => {}) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { handleMuxEvent, mpsReconnectHandler } from "@/app/store/mps";
import { __resetTabSwitchCover, beginTabSwitchCover, revealTabSwitchCover, TAB_SWITCH_COVER_FADE_MS } from "@/app/store/tab-switch-cover";
import type { StreamFlushQueue } from "../stream-flush-queue";
import { useShellNodeStream } from "./useShellNodeStream";
import { useToolChunkStream } from "./useToolChunkStream";

const BLOCK = "resent-block";

const emit = (event: string, scope: string, data: object) => handleMuxEvent({ event, scopes: [scope], data } as any);
const line = (content: string, timestamp = 1_000) => ({ op: "chunk", tool_id: "t1", kind: "stdout", content, timestamp });
const toolLine = (content: string, timestamp?: number) => emit("tool_chunk", `block:${BLOCK}`, line(content, timestamp));
const numbered = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => `line ${from + i}`);
const send = (lines: string[]) => lines.forEach((l) => toolLine(l));

let dispose: () => void = () => {};
afterEach(() => dispose());

/** Both output hooks of one pane, and what they handed to its queue. */
function mount() {
    const tool: string[] = [];
    const shell: string[] = [];
    const queue = {
        pushToolChunk: (_id: string, chunk: { content: string }) => tool.push(chunk.content),
        pushShellCreate: () => {},
        pushShellChunk: (id: string, chunk: { content: string }) => shell.push(`${id} ${chunk.content.trimEnd()}`),
        pushShellExit: (id: string) => shell.push(`${id} exit`),
        scheduleFlush: () => {},
    } as unknown as StreamFlushQueue;
    createRoot((done) => {
        dispose = done;
        useToolChunkStream({ blockId: BLOCK, queue });
        useShellNodeStream({ blockId: BLOCK, queue });
    });
    return { tool, shell };
}

describe("output srv sends again after a reconnect", () => {
    it("is not drawn twice, and what was printed meanwhile is", () => {
        const { tool } = mount();
        send(numbered(1, 7));
        mpsReconnectHandler();
        send(numbered(1, 28));
        send(numbered(29, 30));
        expect(tool).toEqual(numbered(1, 30));
    });

    it("keeps lines that were really printed more than once", () => {
        const { tool } = mount();
        send(["}", "}"]);
        mpsReconnectHandler();
        send(["}", "}", "}"]);
        expect(tool).toEqual(["}", "}", "}"]);
    });

    it("finds its place when srv no longer keeps the oldest lines", () => {
        const { tool } = mount();
        send(numbered(1, 5));
        mpsReconnectHandler();
        send(numbered(3, 7));
        expect(tool).toEqual(numbered(1, 7));
    });

    // What is held to compare with is bounded, by count and by size, above what srv keeps.
    it("still finds what srv sends again after a long run of output, or of long lines", () => {
        const many = mount();
        send(numbered(1, 5_000));
        mpsReconnectHandler();
        send(numbered(3_977, 5_001));
        expect(many.tool).toEqual(numbered(1, 5_001));
        dispose();

        const long = mount();
        const wide = numbered(1, 40).map((l) => l.padEnd(100_000, "."));
        send(wide);
        mpsReconnectHandler();
        send([...wide.slice(20), "end"]);
        expect(long.tool).toHaveLength(41);
    });

    // srv replays a scope once per connection, so a pane mounted again on it was sent only the lines since. After a
    // drop it is sent the older ones too, ahead of those.
    it("is not drawn twice in a pane mounted again, which had only the newest lines", () => {
        const { tool } = mount();
        send(numbered(4, 6));
        mpsReconnectHandler();
        send(numbered(1, 7));
        expect([...tool].sort()).toEqual(numbered(1, 7));
    });

    it("is not drawn twice when a line was still held by a tab switch's fade as the window reconnected", () => {
        vi.useFakeTimers();
        try {
            __resetTabSwitchCover();
            const { tool } = mount();
            send(numbered(1, 3));
            beginTabSwitchCover("tab-2");
            revealTabSwitchCover(1);
            toolLine("line 4");
            mpsReconnectHandler();
            send(numbered(1, 5));
            vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS + 100);
            expect(tool).toEqual(numbered(1, 5));
        } finally {
            __resetTabSwitchCover();
            vi.useRealTimers();
        }
    });

    // The counts are kept only for as long as the resent lines can be on their way.
    it("stops looking for resent lines a while after the reconnect", () => {
        vi.useFakeTimers();
        try {
            const { tool } = mount();
            send(["}"]);
            mpsReconnectHandler();
            vi.advanceTimersByTime(60_000);
            send(["}"]);
            expect(tool).toEqual(["}", "}"]);
        } finally {
            vi.useRealTimers();
        }
    });

    it("holds through a second reconnect", () => {
        const { tool } = mount();
        send(numbered(1, 3));
        mpsReconnectHandler();
        send(numbered(1, 5));
        mpsReconnectHandler();
        send(numbered(1, 6));
        expect(tool).toEqual(numbered(1, 6));
    });

    it("draws new lines when srv kept none, as after its restart", () => {
        const { tool } = mount();
        send(numbered(1, 3));
        mpsReconnectHandler();
        send(numbered(4, 5));
        expect(tool).toEqual(numbered(1, 5));
    });

    it("is not drawn twice in a shell's row either, each shell by its own", () => {
        const { shell } = mount();
        for (const id of ["s1", "s2"]) emit("shell_node_create", `block:${BLOCK}`, { shell_id: id, cmd: "c", title: "t", timestamp: 1 });
        const out = (id: string, content: string) => emit("shell_chunk", `shell:${id}`, { op: "chunk", shell_id: id, kind: "stdout", content, timestamp: 1_000 });
        out("s1", "a");
        out("s2", "a");
        mpsReconnectHandler();
        out("s1", "a");
        out("s1", "b");
        out("s2", "a");
        out("s2", "b");
        expect(shell).toEqual(["s1 a", "s2 a", "s1 b", "s2 b"]);
    });
});
