// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { AGENT_COMPACT_WINDOW_MS, compactionHistoryDetails, latestCompaction, readAgentCompactAt, selfCompactAt } from "./compaction-hover";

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

describe("compactionHistoryDetails", () => {
    it("has the running compaction first, then the last finished one", () => {
        const lines = compactionHistoryDetails({ last: card("a", Date.now()), running: { trigger: "auto", startedAt: Date.now() } });
        expect(lines).toHaveLength(2);
        expect(lines[0].textKey).toBe("agent.sessionStats.contextCompactingNow");
        expect(lines[1].textKey).toBe("agent.sessionStats.contextLastCompaction");
    });

    it("does not also say there is none while the first one runs", () => {
        const lines = compactionHistoryDetails({ last: null, running: { trigger: "manual", startedAt: Date.now() } });
        expect(lines).toHaveLength(1);
        expect(lines[0].textKey).toBe("agent.sessionStats.contextCompactingNow");
    });

    it("says nothing when there is none", () => {
        expect(compactionHistoryDetails({ last: null })).toEqual([]);
    });
});

describe("a compaction the agent scheduled itself", () => {
    const at = Date.now();
    const manual = (timestamp: number) => ({ ...(card("m", timestamp) as object), trigger: "manual" }) as never;

    it("is named as the agent's when srv sent it just before the manual compaction", () => {
        const lines = compactionHistoryDetails({ last: manual(at + 120_000), agentSentAt: at });
        expect(lines[0].params?.cause).toContain("the agent chose to compact (Agents compact)");
    });

    it("is still an unattributed /compact when none was sent, or the agent's was sent after it, or long before it", () => {
        expect(compactionHistoryDetails({ last: manual(at + 1_000), agentSentAt: null })[0].params?.cause).toContain("a /compact");
        expect(compactionHistoryDetails({ last: manual(at - 1_000), agentSentAt: at })[0].params?.cause).toContain("a /compact");
        expect(compactionHistoryDetails({ last: manual(at + AGENT_COMPACT_WINDOW_MS + 1), agentSentAt: at })[0].params?.cause).toContain("a /compact");
    });

    it("never turns an automatic compaction into the agent's", () => {
        expect(compactionHistoryDetails({ last: card("a", at + 1_000), agentSentAt: at })[0].params?.cause).toContain("auto-compaction");
    });

    it("names the agent as the cause of the one running now", () => {
        const lines = compactionHistoryDetails({ last: null, running: { trigger: "manual", startedAt: at + 5_000 }, agentSentAt: at });
        expect(lines[0].params?.cause).toContain("the agent chose to compact (Agents compact)");
    });

    it("is read from the pane's meta, and only a real time counts", () => {
        expect(readAgentCompactAt({ "agent:compact_by_agent": { at: 1234 } })).toBe(1234);
        expect(readAgentCompactAt({ "agent:compact_by_agent": null })).toBeNull();
        expect(readAgentCompactAt({ "agent:compact_by_agent": { at: "soon" } })).toBeNull();
        expect(readAgentCompactAt({})).toBeNull();
        expect(readAgentCompactAt(undefined)).toBeNull();
    });
});

describe("selfCompactAt", () => {
    it("is the hint size for a Claude or Codex agent while the hint is on", () => {
        expect(selfCompactAt("claude", true, 400_000)).toBe(400_000);
        expect(selfCompactAt("codex", true, 150_000)).toBe(150_000);
    });

    it("is null when the hint is off, the size is unusable, or the agent is not offered the choice", () => {
        expect(selfCompactAt("claude", false, 400_000)).toBeNull();
        expect(selfCompactAt("claude", true, 0)).toBeNull();
        expect(selfCompactAt("claude", true, "400000")).toBeNull();
        expect(selfCompactAt("gemini", true, 400_000)).toBeNull();
        expect(selfCompactAt(undefined, true, 400_000)).toBeNull();
    });
});
