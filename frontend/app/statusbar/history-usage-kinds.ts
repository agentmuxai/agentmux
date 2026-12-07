// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the conversation-history total is made of (`history.usage`'s `kinds`), and the one problem a person can act on
 * (`problem`). Shared by the status-bar panel and the Audit pane's Storage section.
 */

import { t } from "@/app/i18n/i18n";
import type { HistoryUsage } from "@/types/rpc/HistoryUsage";
import type { HistoryUsageKind } from "@/types/rpc/HistoryUsageKind";
import type { HistoryUsageProblem } from "@/types/rpc/HistoryUsageProblem";

/** A kind's name, as the panel shows it. A kind from a newer srv that this build does not know is shown as Other. */
export function kindLabel(key: string): string {
    switch (key) {
        case "messages":
            return t("historyUsage.kind.messages");
        case "jekts":
            return t("historyUsage.kind.jekts");
        case "thinking":
            return t("historyUsage.kind.thinking");
        case "tool_calls":
            return t("historyUsage.kind.toolCalls");
        case "tool_results":
            return t("historyUsage.kind.toolResults");
        default:
            return t("historyUsage.kind.misc");
    }
}

/** A hover note for a kind whose name alone does not say what is in it, or null for the others. */
export function kindNote(key: string): string | null {
    switch (key) {
        case "messages":
            return t("historyUsage.kindNote.messages");
        case "jekts":
            return t("historyUsage.kindNote.jekts");
        default:
            return null;
    }
}

/** The kinds worth a row, in the order the srv sent them: a kind with nothing in it is left out. */
export function shownKinds(usage: Pick<HistoryUsage, "kinds">): HistoryUsageKind[] {
    return (usage.kinds ?? []).filter((k) => k.bytes > 0);
}

/** A kind's share of the total, 0 to 100. */
export function kindShare(bytes: number, total: number): number {
    return total > 0 ? Math.min(100, (bytes / total) * 100) : 0;
}

/** The sentence for a problem, or null for none. */
export function problemText(problem: HistoryUsageProblem | undefined): string | null {
    if (!problem) {
        return null;
    }
    switch (problem.key) {
        case "compression_waiting":
            return t("historyUsage.problem.compressionWaiting", { who: problem.detail ?? "" });
        case "store_unreadable":
            return t("historyUsage.problem.storeUnreadable");
        case "breakdown_unreadable":
            return t("historyUsage.problem.breakdownUnreadable");
        default:
            return null;
    }
}
