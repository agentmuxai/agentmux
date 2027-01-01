// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How full the context window is and what the strip says about it: the fill band, the tooltip, and
 * the countdown to auto-compaction. Pure functions of the reading.
 */

import { compactionThreshold } from "@/app/store/agent-pane-state/context-window";
import type { AutoCompactPoint } from "@/app/store/agent-pane-state/auto-compact";
import { t } from "@/app/i18n/i18n";
import { formatCompactNumber, formatExactNumber } from "@/util/format-count";
import { compactionHistoryDetails, type CompactionHistory, type ContextDetailLine } from "./compaction-hover";

type CtxBand = "low" | "mid" | "high" | "critical";

/** The auto-compact point to measure against: the one given, else the CLI's
 *  default for the window (window − 33K), assumed. */
function pointFor(contextWindow: number, point: AutoCompactPoint | null | undefined): AutoCompactPoint {
    return point ?? { kind: "at", tokens: compactionThreshold(contextWindow), source: "assumed" };
}

/** How close the reading is to auto-compacting; against the window itself when
 *  auto-compaction is off (the CLI then stops at the window) or unknown. */
export function ctxBand(tokens: number, contextWindow: number, point?: AutoCompactPoint | null): CtxBand {
    const p = pointFor(contextWindow, point);
    const fraction = tokens / (p.kind === "at" ? p.tokens : contextWindow);
    if (fraction >= 0.9) return "critical";
    if (fraction >= 0.75) return "high";
    if (fraction >= 0.5) return "mid";
    return "low";
}

/** What the hover says about compacting: the agent's own choice first (when it is offered one), then the point it compacts at on its own if it makes none. */
function autoCompactDetails(
    p: { tokens: number; source: string },
    tokens: number,
    selfCompactAt: number | null | undefined
): ContextDetailLine[] {
    const left = formatExactNumber(Math.max(0, p.tokens - tokens));
    if (selfCompactAt != null && selfCompactAt > 0 && selfCompactAt < p.tokens) {
        return [
            {
                parts: [
                    { text: t("composerStrip.ctxSelfCompactPrefix") },
                    { text: formatExactNumber(selfCompactAt), strong: true },
                    { text: t("composerStrip.ctxSelfCompactSuffix") },
                ],
                quiet: true,
            },
            {
                parts: [
                    { text: t("composerStrip.ctxAutoCompactBackstopPrefix") },
                    { text: formatExactNumber(p.tokens), strong: true },
                    { text: t("composerStrip.ctxAutoCompactBackstopMiddle") },
                    { text: left, strong: true },
                    { text: t("composerStrip.ctxAutoCompactBackstopSuffix") },
                ],
                quiet: true,
            },
        ];
    }
    return [
        {
            parts: [
                { text: t(p.source === "reported" ? "composerStrip.ctxAutoCompactPrefix" : "composerStrip.ctxAutoCompactAroundPrefix") },
                { text: formatExactNumber(p.tokens), strong: true },
                { text: t(p.source === "reported" ? "composerStrip.ctxAutoCompactMiddle" : "composerStrip.ctxAutoCompactAroundMiddle") },
                { text: left, strong: true },
                { text: t("composerStrip.ctxAutoCompactSuffix") },
            ],
            quiet: true,
        },
    ];
}

export function contextDetails(
    tokens: number,
    contextWindow: number | undefined,
    note: string | undefined,
    point?: AutoCompactPoint | null,
    history?: CompactionHistory,
    selfCompactAt?: number | null,
): ContextDetailLine[] {
    const lines: ContextDetailLine[] = [];
    if (contextWindow == null || contextWindow <= 0) {
        lines.push({
            parts: [
                { text: `${t("agent.sessionStats.context")}: ` },
                { text: formatExactNumber(tokens), strong: true },
                { text: t("agent.sessionStats.contextWindowUnknownSuffix") },
            ],
        });
    } else {
        const pct = Math.min(100, (tokens / contextWindow) * 100).toFixed(1);
        lines.push({
            parts: [
                { text: `${t("agent.sessionStats.contextWindow")}: ` },
                { text: formatExactNumber(tokens), strong: true },
                { text: t("agent.sessionStats.contextSeparator") },
                { text: formatExactNumber(contextWindow), strong: true },
                { text: t("agent.sessionStats.contextPercentOpen") },
                { text: pct, strong: true },
                { text: t("agent.sessionStats.contextPercentClose") },
            ],
        });
        lines.push({ parts: [{ text: t("composerStrip.ctxLatestCall") }], quiet: true });
        const p = pointFor(contextWindow, point);
        if (p.kind === "off") lines.push({ parts: [{ text: t("composerStrip.ctxCompactOff") }], quiet: true });
        else if (p.kind !== "unknown") lines.push(...autoCompactDetails(p, tokens, selfCompactAt));
    }
    if (history) lines.push(...compactionHistoryDetails(history));
    if (note) lines.push({ parts: [{ text: note }], quiet: true });
    return lines;
}

/**
 * Tier 3 of docs/specs/SPEC_COMPACTION_DETECTION_AND_HANDLING_2026_07_31.md
 * §7 — explicit countdown language, surfaced inline (not hover-gated) once
 * the fill level is worth calling out (mid band and above). Predicts only
 * the `auto` trigger: `compactionThreshold(window) − tokens` is the
 * distance to the CLI's own auto-compact point, computable every turn
 * (Tier 0's groundwork) — a manual `/compact` can happen at any fill level
 * and is fundamentally unpredictable, so this must never be read as "the"
 * time compaction will happen, only as "no sooner than."
 */
export function compactionCountdownText(tokens: number, window: number, point?: AutoCompactPoint | null): string | null {
    const p = pointFor(window, point);
    if (p.kind !== "at") return null;
    const band = ctxBand(tokens, window, p);
    if (band === "low") return null;
    const remaining = Math.max(0, p.tokens - tokens);
    return `~${formatCompactNumber(remaining)} to auto-compact`;
}
