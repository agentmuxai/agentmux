// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the context reading's hover says about compactions: the latest one that happened (when, the sizes before and after, why)
 * and the one running now. The words are in en.json (`composerStrip.ctx*`).
 */

import { t } from "@/app/i18n/i18n";
import type { CompactionState } from "@/app/store/agent-pane-state/types";
import { formatExactNumber } from "@/util/format-count";
import { formatTimeOrDate } from "@/util/format-time";
import type { ContextCompactedNode } from "../../../agent-model/types";

/** The context size from which AgentMux reminds an agent (once, as a turn ends) that it may compact before its next task, or null when this agent gets no
 *  such reminder: only Claude and Codex agents do, and only while the "Suggest compacting" hint (`agent:compacthints`) is not off. */
export function selfCompactAt(providerId: string | undefined, hintsOn: unknown, hintAt: unknown): number | null {
    if (providerId !== "claude" && providerId !== "codex") return null;
    if (hintsOn === false) return null;
    return typeof hintAt === "number" && hintAt > 0 ? hintAt : null;
}

/** The compaction facts the hover reports: `last` is the latest finished one (null: none in this conversation), `running` the one in progress. */
export interface CompactionHistory {
    last: ContextCompactedNode | null;
    running?: CompactionState | null;
    /** When srv sent the compaction the agent scheduled itself (`Agents compact`); a manual compaction right after it is the agent's. */
    agentSentAt?: number | null;
}

/** The pane meta key srv sets when it sends a compaction the agent scheduled itself (`{ at }`). */
export const AGENT_COMPACT_META_KEY = "agent:compact_by_agent";

/** How long after srv sent such a compaction a manual one still counts as it (the CLI reports both as `manual`; the compaction itself takes minutes). */
export const AGENT_COMPACT_WINDOW_MS = 15 * 60_000;

/** When srv sent the agent's own scheduled compaction, from the pane's meta; null when none is marked. */
export function readAgentCompactAt(meta: Record<string, unknown> | null | undefined): number | null {
    const at = (meta?.[AGENT_COMPACT_META_KEY] as { at?: unknown } | null | undefined)?.at;
    return typeof at === "number" && Number.isFinite(at) && at > 0 ? at : null;
}

/** The latest compaction card in the document, or null when the conversation holds none. The document is in order, so the scan runs from the end. */
export function latestCompaction(nodes: ReadonlyArray<{ type: string }>): ContextCompactedNode | null {
    for (let i = nodes.length - 1; i >= 0; i--) {
        if (nodes[i].type === "context_compacted") return nodes[i] as ContextCompactedNode;
    }
    return null;
}

/** Why a compaction at `atMs` happened: "manual" is the person's, unless srv sent the agent's own just before it. */
function causeText(trigger: "manual" | "auto" | undefined, atMs: number, agentSentAt: number | null | undefined): string {
    if (trigger === "manual" && agentSentAt != null && atMs >= agentSentAt && atMs - agentSentAt <= AGENT_COMPACT_WINDOW_MS) {
        return t("composerStrip.ctxCause.agent");
    }
    if (trigger === "manual") return t("composerStrip.ctxCause.manual");
    if (trigger === "auto") return t("composerStrip.ctxCause.auto");
    return t("composerStrip.ctxCause.unknown");
}

/** The hover's lines about compactions, in reading order: the running one, then the latest finished one (or that there is none). */
export function compactionHistoryLines(history: CompactionHistory): string[] {
    const lines: string[] = [];
    if (history.running) {
        lines.push(
            t("composerStrip.ctxCompactingNow", { cause: causeText(history.running.trigger, history.running.startedAt, history.agentSentAt), when: formatTimeOrDate(history.running.startedAt) }),
        );
    }
    const last = history.last;
    if (!last) {
        return lines;
    }
    const when = formatTimeOrDate(last.timestamp);
    const cause = causeText(last.trigger, last.timestamp, history.agentSentAt);
    const before = formatExactNumber(last.tokensBefore);
    if (last.contextAfter != null || last.source !== "real") {
        // A real boundary's `tokensAfter` is the summary alone; the context's own size comes with the next call (`contextAfter`). The inferred card's `tokensAfter` is the whole next prompt.
        const after = formatExactNumber(last.contextAfter ?? last.tokensAfter);
        lines.push(t("composerStrip.ctxLastCompaction", { when, cause, before, after }));
    } else {
        lines.push(t("composerStrip.ctxLastCompactionSummary", { when, cause, before, summary: formatExactNumber(last.tokensAfter) }));
    }
    return lines;
}

/** The hover when there is no context reading to describe (the reading is cleared by a compaction until the next call): the compaction lines alone, or undefined without the history. */
export function compactionOnlyTitle(history: CompactionHistory | undefined): string | undefined {
    return history ? compactionHistoryLines(history).join("\n") : undefined;
}
