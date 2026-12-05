// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { compactionHistoryLines, latestCompaction } from "./compaction-hover";

const card = (id: string, timestamp: number) =>
    ({ type: "context_compacted", id, tokensBefore: 100_000, tokensAfter: 4_000, contextAfter: 30_000, timestamp, source: "real", trigger: "auto" }) as never;

describe("latestCompaction", () => {
    it("is the last compaction card in the document", () => {
        const doc = [{ type: "user_message" }, card("a", 1), { type: "agent_message" }, card("b", 2), { type: "agent_message" }];
        expect((latestCompaction(doc) as { id: string }).id).toBe("b");
    });

    it("is null when the document holds none, or is empty", () => {
        expect(latestCompaction([{ type: "user_message" }])).toBeNull();
        expect(latestCompaction([])).toBeNull();
    });
});

describe("compactionHistoryLines", () => {
    it("has the running compaction first, then the last finished one", () => {
        const lines = compactionHistoryLines({ last: card("a", Date.now()), running: { trigger: "auto", startedAt: Date.now() } });
        expect(lines).toHaveLength(2);
        expect(lines[0]).toMatch(/^Compacting now \(auto-compaction\), started /);
        expect(lines[1]).toMatch(/^Last compaction: /);
    });

    it("does not also say there is none while the first one runs", () => {
        const lines = compactionHistoryLines({ last: null, running: { trigger: "manual", startedAt: Date.now() } });
        expect(lines).toHaveLength(1);
        expect(lines[0]).toMatch(/^Compacting now/);
    });

    it("says there is none, once", () => {
        expect(compactionHistoryLines({ last: null })).toEqual(["No compaction yet in this conversation."]);
    });
});
