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
import { compactionHistoryLines, type CompactionHistory } from "./compaction-hover";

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
function autoCompactLines(p: { tokens: number; source: string }, tokens: number, selfCompactAt: number | null | undefined): string {
    const sizes = { tokens: formatExactNumber(p.tokens), left: formatExactNumber(Math.max(0, p.tokens - tokens)) };
    if (selfCompactAt != null && selfCompactAt > 0 && selfCompactAt < p.tokens) {
        const own = t("composerStrip.ctxSelfCompact", { hintAt: formatExactNumber(selfCompactAt) });
        return `${own}\n${t("composerStrip.ctxAutoCompactBackstop", sizes)}`;
    }
    return t(p.source === "reported" ? "composerStrip.ctxAutoCompact" : "composerStrip.ctxAutoCompactAround", sizes);
}

export function contextTitle(
    tokens: number,
    contextWindow: number | undefined,
    note: string | undefined,
    point?: AutoCompactPoint | null,
    history?: CompactionHistory,
    selfCompactAt?: number | null,
): string {
    // The compactions that happened or are running, before the note. Left out when the caller has no document to read them from.
    const past = history ? compactionHistoryLines(history).map((line) => `\n${line}`).join("") : "";
    const tail = `${past}${note ? `\n${note}` : ""}`;
    if (contextWindow == null) {
        return `Context: ${formatExactNumber(tokens)} tokens${tail}`;
    }
    const pct = ((tokens / contextWindow) * 100).toFixed(1);
    const p = pointFor(contextWindow, point);
    const compactLine =
        p.kind === "unknown" ? "" : `\n${p.kind === "off" ? t("composerStrip.ctxCompactOff") : autoCompactLines(p, tokens, selfCompactAt)}`;
    return (
        `Context window: ${formatExactNumber(tokens)} / ${formatExactNumber(contextWindow)} tokens (${pct}%)\n` +
        `This is the conversation sent to the model on its latest call.` +
        compactLine +
        tail
    );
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
