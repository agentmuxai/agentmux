// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the context details panel says about the latest finished compaction
 * and the one running now. Each line is a translated sentence.
 */

import { t } from "@/app/i18n/i18n";
import type { Params } from "@/app/i18n/translate";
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

/** The compaction facts the details panel reports: `last` is the latest finished one (null: none in this conversation), `running` the one in progress. */
export interface CompactionHistory {
    last: ContextCompactedNode | null;
    running?: CompactionState | null;
    /** When srv sent the compaction the agent scheduled itself (`Agents compact`); a manual compaction right after it is the agent's. */
    agentSentAt?: number | null;
}

export interface ContextDetailLine {
    textKey?: string;
    params?: Params;
    text?: string;
    quiet?: boolean;
    topic?: boolean;
}

/** The pane meta key srv sets when it sends a compaction the agent scheduled itself (`{ at }`). */
const AGENT_COMPACT_META_KEY = "agent:compact_by_agent";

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
        return t("agent.sessionStats.compactionCause.agent");
    }
    if (trigger === "manual") return t("agent.sessionStats.compactionCause.manual");
    if (trigger === "auto") return t("agent.sessionStats.compactionCause.auto");
    return t("agent.sessionStats.compactionCause.unknown");
}

/** The compaction facts as translated lines, with emphasis owned by each locale string. */
export function compactionHistoryDetails(history: CompactionHistory): ContextDetailLine[] {
    const lines: ContextDetailLine[] = [];
    if (history.running) {
        lines.push({
            textKey: "agent.sessionStats.contextCompactingNow",
            params: {
                cause: causeText(history.running.trigger, history.running.startedAt, history.agentSentAt),
                when: formatTimeOrDate(history.running.startedAt),
            },
            topic: true,
        });
    }
    const last = history.last;
    if (!last) return lines;
    const when = formatTimeOrDate(last.timestamp);
    const cause = causeText(last.trigger, last.timestamp, history.agentSentAt);
    const before = formatExactNumber(last.tokensBefore);
    // contextAfter is the next call's context; tokensAfter can be only the summary.
    if (last.contextAfter != null || last.source !== "real") {
        const after = formatExactNumber(last.contextAfter ?? last.tokensAfter);
        lines.push({ textKey: "agent.sessionStats.contextLastCompaction", params: { when, cause, before, after }, topic: true });
    } else {
        lines.push({
            textKey: "agent.sessionStats.contextLastCompactionSummary",
            params: { when, cause, before, summary: formatExactNumber(last.tokensAfter) },
            topic: true,
        });
    }
    return lines;
}
