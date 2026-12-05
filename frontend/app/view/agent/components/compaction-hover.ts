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

/** The compaction facts the hover reports: `last` is the latest finished one (null: none in this conversation), `running` the one in progress. */
export interface CompactionHistory {
    last: ContextCompactedNode | null;
    running?: CompactionState | null;
}

/** The latest compaction card in the document, or null when the conversation holds none. The document is in order, so the scan runs from the end. */
export function latestCompaction(nodes: ReadonlyArray<{ type: string }>): ContextCompactedNode | null {
    for (let i = nodes.length - 1; i >= 0; i--) {
        if (nodes[i].type === "context_compacted") return nodes[i] as ContextCompactedNode;
    }
    return null;
}

function causeText(trigger: "manual" | "auto" | undefined): string {
    if (trigger === "manual") return t("composerStrip.ctxCause.manual");
    if (trigger === "auto") return t("composerStrip.ctxCause.auto");
    return t("composerStrip.ctxCause.unknown");
}

/** The hover's lines about compactions, in reading order: the running one, then the latest finished one (or that there is none). */
export function compactionHistoryLines(history: CompactionHistory): string[] {
    const lines: string[] = [];
    if (history.running) {
        lines.push(
            t("composerStrip.ctxCompactingNow", { cause: causeText(history.running.trigger), when: formatTimeOrDate(history.running.startedAt) }),
        );
    }
    const last = history.last;
    if (!last) {
        if (!history.running) lines.push(t("composerStrip.ctxCompactNone"));
        return lines;
    }
    const when = formatTimeOrDate(last.timestamp);
    const cause = causeText(last.trigger);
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
