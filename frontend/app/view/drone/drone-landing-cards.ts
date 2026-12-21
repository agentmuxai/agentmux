// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the Drone landing view's cards say, as plain functions: what a template starts on and touches, how a drone
// of "My drones" is doing, and the order and filter of each list. No component here, so each has a test of its own.

import { t } from "@/app/i18n/i18n";
import type { StatusTone } from "@/app/element/ui";
import { matchesEveryWord } from "@/app/util/fuzzysearch";
import type { DroneCardInfo } from "@/types/rpc/DroneCardInfo";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { JobTemplateInfo } from "@/types/rpc/JobTemplateInfo";

import { triggerKindIcon } from "./drone-trigger-kind";

/** The templates about developing AgentMux itself: they stay in the catalog, under a group of their own. */
const DEVELOPMENT_TEMPLATES: readonly string[] = [
    "agentmux.after-upgrade-check",
    "agentmux.triage-failed-nightly",
    "agentmux.rerun-flaky-job",
    "agentmux.merged-pr-still-claimed",
    "agentmux.verify-release",
];

/** The card that starts a drone from one empty Agent step. It has no template behind it. */
export const BLANK_CARD = "blank";

export const isDevelopmentTemplate = (info: JobTemplateInfo): boolean => DEVELOPMENT_TEMPLATES.includes(info.id);

/** What starts a template's drone, in words: its trigger kind, and for an event its source. */
export function startsOn(info: JobTemplateInfo): string {
    const trigger = info.manifest?.trigger ?? null;
    const kind = typeof trigger?.kind === "string" ? trigger.kind : "manual";
    if (kind === "cron") return t("drone.landing.starts.cron");
    if (kind === "event") {
        switch (typeof trigger?.source === "string" ? trigger.source : "") {
            case "webhook_local":
                return t("drone.landing.starts.webhookLocal");
            case "file_watch":
                return t("drone.landing.starts.fileWatch");
            case "poll":
                return t("drone.landing.starts.poll");
            case "app_event":
                return t("drone.landing.starts.appEvent");
            default:
                return t("drone.landing.starts.event");
        }
    }
    return t("drone.landing.starts.manual");
}

/** The glyph for what starts a template's drone, beside startsOn's words: the same icon its trigger carries elsewhere. */
export function startsOnIcon(info: JobTemplateInfo): string {
    const trigger = info.manifest?.trigger ?? null;
    const kind = typeof trigger?.kind === "string" ? trigger.kind : "manual";
    const source = typeof trigger?.source === "string" ? trigger.source : undefined;
    return triggerKindIcon(kind, source);
}

/** What a template touches beyond its own run, from what it declares and what its graph does (at most three, most telling first). */
export function touches(info: JobTemplateInfo): string[] {
    const out: string[] = [];
    const outputs = info.manifest?.outputs ?? [];
    if (outputs.some((o) => o.startsWith("message"))) out.push(t("drone.landing.touches.tells"));
    if (outputs.includes("kanban_task")) out.push(t("drone.landing.touches.files"));
    if (outputs.some((o) => !o.startsWith("message") && o !== "kanban_task")) out.push(t("drone.landing.touches.changes"));
    if ((info.drone?.credentials.length ?? 0) > 0) out.push(t("drone.landing.touches.credential"));
    if ((info.drone?.agents ?? 0) > 0 && out.length < 3) out.push(t("drone.landing.touches.agent"));
    return out.slice(0, 3);
}

/** The class of one "what it touches" fact on a card: what changes something outside, or reads a credential, stands out; telling an agent or filing a task reads as the usual. */
export function touchClass(label: string): string {
    const careful = [t("drone.landing.touches.changes"), t("drone.landing.touches.credential")];
    return careful.includes(label) ? "drone-meta-careful" : "drone-meta-tells";
}

/** The state of a template as its card's dot: an approved one is ready, one that waits for approval says so. */
export function templateStatus(info: JobTemplateInfo): { tone: StatusTone; label: string } {
    switch (info.state) {
        case "approved":
            return { tone: "ok", label: t("drone.templates.approved") };
        case "needs_approval":
            return { tone: "warn", label: t("drone.landing.asksFirst") };
        case "changed":
            return { tone: "warn", label: t("drone.templates.changed") };
        default:
            return { tone: "error", label: t("drone.templates.invalid") };
    }
}

/** Whether a template matches what was typed in the filter box: its name, its description or its id. */
export function templateMatches(info: JobTemplateInfo, query: string): boolean {
    return matchesEveryWord(query, info.manifest?.name, info.manifest?.description, info.id);
}

/** Who made a drone, for the small mark: the agent's id, or null when the person made it (no owner is recorded) or no record says. */
export function madeBy(card: DroneCardInfo | undefined): string | null {
    const owner = (card?.owner ?? "").trim();
    return owner === "" || owner === "operator" ? null : owner;
}

/** How a drone is doing, as the dot on its card: running, needs a person, on, or off. */
export function droneStatus(card: DroneCardInfo | undefined): { tone: StatusTone; label: string } {
    const status = card?.last_run?.status ?? "";
    if (status === "running") return { tone: "busy", label: t("drone.landing.state.running") };
    if (status === "needs_attention" || status === "waiting") return { tone: "warn", label: t("drone.landing.state.needsYou") };
    if ((card?.enabled_jobs ?? 0) > 0) return { tone: "ok", label: t("drone.landing.state.on") };
    return { tone: "idle", label: t("drone.landing.state.off") };
}

/** How a run ended, as a plain word: the stored status names (`needs_attention`) are the engine's, not the person's. */
export function runWord(status: string): string {
    switch (status) {
        case "done":
            return t("drone.landing.run.done");
        case "failed":
            return t("drone.landing.run.failed");
        case "cancelled":
            return t("drone.landing.run.cancelled");
        case "needs_attention":
            return t("drone.landing.run.needsYou");
        case "waiting":
            return t("drone.landing.run.waiting");
        default:
            return status;
    }
}

/** When a drone was last used: its newest run's end, else when it was last saved. */
function lastUsed(drone: DroneDefinition, card: DroneCardInfo | undefined): number {
    return Math.max(card?.last_run?.ended_at ?? 0, drone.updated_at);
}

export type DroneSort = "recent" | "name";

/** The drones that match the filter, in the chosen order. */
export function shownDrones(
    drones: readonly DroneDefinition[],
    cards: Record<string, DroneCardInfo>,
    query: string,
    sort: DroneSort,
): DroneDefinition[] {
    const kept = drones.filter((d) => matchesEveryWord(query, d.name, d.description));
    return kept.sort((a, b) =>
        sort === "name"
            ? a.name.localeCompare(b.name)
            : lastUsed(b, cards[b.id]) - lastUsed(a, cards[a.id]) || a.name.localeCompare(b.name),
    );
}
