// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The words and icons of the status bar's summary (docs/specs/SPEC_STATUS_BAR_COMPACT_SUMMARY_AND_VAULT_REQUESTS_2026_11_15.md §2).
 * Kept out of the components so each sentence is a test and the literal-text ratchet counts none.
 */

import type { EndedAsk } from "@/app/notification/ended-asks";
import type { Summary, SummaryClick } from "./summary";
import type { PartId } from "./summary-kinds";
import { t } from "@/app/i18n/i18n";

export const PART_ICON: Record<PartId, string> = {
    agents: "robot",
    asks: "circle-question",
    browser: "globe",
    vault: "vault",
    signedout: "right-to-bracket",
    quota: "hourglass-half",
    held: "envelope",
    tasks: "list-check",
};

export const SUMMARY_TEXT = {
    get title() { return t("summaryText.title"); },
    get empty() { return t("summaryText.empty"); },
    get swarm() { return t("summaryText.openSwarm"); },
    section: {
        get asks() { return t("summaryText.section.asks"); },
        get browser() { return t("deeplinks.views.browser"); },
        vault: "Vault",
        get signedout() { return t("atlas.state.signedOut"); },
        get quota() { return t("atlas.state.limited"); },
        get held() { return t("summaryText.section.held"); },
        get tasks() { return t("atlas.card.tasks"); },
        get agents() { return t("settings.sections.agents"); },
    } as Record<PartId, string>,
    get anotherWindow() { return t("attentionToast.anotherWindow"); },
    get ended() { return t("summaryText.ended"); },
};

/** What a part says in its tooltip: the number spelled out. */
export function partTip(id: PartId, n: number): string {
    switch (id) {
        case "agents":
            return n === 0 ? t("summaryText.noAgents") : t("summaryText.tip.agents", { count: n });
        case "asks":
            return t("summaryText.tip.asks", { count: n });
        case "browser":
            return t("summaryText.tip.browser", { count: n });
        case "vault":
            return t("summaryText.tip.vault", { count: n });
        case "signedout":
            return t("summaryText.tip.signedout", { count: n });
        case "quota":
            return t("summaryText.tip.quota", { count: n });
        case "held":
            return t("summaryText.tip.held", { count: n });
        case "tasks":
            return t("summaryText.tip.tasks", { count: n });
    }
}

/** The asks that already ended, in words. */
export function endedTip(n: number): string {
    return t("summaryText.endedTip", { count: n });
}

/** The whole sentence, for the item's label and the narrow bar's badge. */
export function summaryTip(s: Summary): string {
    const shown = s.parts.filter((p) => p.count > 0);
    const text = shown.map((p) => partTip(p.id, p.count)).join(", ");
    if (s.waiting > 0) return t("summaryText.clickWho", { text });
    if (s.ended.length > 0) return t("summaryText.clickThem", { text: [text, endedTip(s.ended.length)].filter(Boolean).join(", ") });
    return t("summaryText.clickSwarm", { text });
}

const clock = (ms: number): string => {
    const s = Math.max(0, Math.round(ms / 1000));
    return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
};

/** How an ask that ended ended, and how long it had waited: "answered after 1:12". */
export function endedLine(a: Pick<EndedAsk, "how" | "since" | "endedAt">): string {
    const time = clock(a.endedAt - a.since);
    return a.how === "answered" ? t("summaryText.answeredAfter", { time }) : t("summaryText.closedAfter", { time });
}

/** A row's button: where it goes, in a word. */
export function rowButton(click: SummaryClick, parked: boolean): string {
    switch (click.to) {
        case "pane":
            return parked ? t("kanban.drawer.open") : t("summaryText.go");
        case "kanban":
        case "swarm":
            return t("kanban.drawer.open");
        default:
            return t("vaultRowAsks.answer");
    }
}

/** The accessible name of a row's button. */
export function rowButtonLabel(click: SummaryClick, name: string, parked: boolean): string {
    switch (click.to) {
        case "pane":
            return parked ? t("deeplinks.palette.open", { name }) : t("attentionToast.goTo", { name });
        case "kanban":
            return t("summaryText.openKanban");
        case "swarm":
            return t("summaryText.openInSwarm", { name });
        default:
            return t("summaryText.answerName", { name });
    }
}

/** The countdown of a Vault use that goes ahead on silence: "goes ahead in 0:12 unless you deny". */
export function goesAheadText(atMs: number, nowMs: number): string {
    const left = Math.max(0, Math.ceil((atMs - nowMs) / 1000));
    return t("summaryText.goesAhead", { time: `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}` });
}
