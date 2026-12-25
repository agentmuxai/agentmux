// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * How an agent's seat reads wherever it is shown: the My Agents tile's role
 * badge and "reports to" line, and the agent pane header's tooltip
 * (docs/specs/SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md §4). One set of words,
 * so a seat reads the same on every surface.
 */

import type { SeatHue } from "@/app/element/ui/tag-tokens";
import type { AgentSeat } from "@/types/rpc/AgentSeat";
import type { SeatLead } from "@/types/rpc/SeatLead";
import type { SeatSummary } from "@/types/rpc/SeatSummary";
import { t } from "@/app/i18n/i18n";

export type SeatRole = AgentSeat["role"];

/** The roles, in the order the Seat tab offers them, with their labels. */
export const SEAT_ROLES: { value: SeatRole; label: string }[] = [
    { value: "foreman", get label() { return t("seatFormat.role.foreman"); } },
    { value: "leader", get label() { return t("seatFormat.role.leader"); } },
    { value: "worker", get label() { return t("seatFormat.role.worker"); } },
    { value: "specialist", get label() { return t("seatFormat.role.specialist"); } },
    { value: "platform_tester", get label() { return t("seatFormat.role.platformTester"); } },
    { value: "analyst", get label() { return t("seatFormat.role.analyst"); } },
    { value: "super", get label() { return t("seatFormat.role.super"); } },
];

/** srv's limits (`backend::agent_seat`), so the tab stops at the same place. */
export const MAX_QUALIFIER_CHARS = 40;
export const MAX_AREA_CHARS = 120;
/** The most further leads a seat names (srv `agent_seat::MAX_ALSO_LEADS`). */
export const MAX_ALSO_LEADS = 4;

/** The block meta key an agent pane holds its agent's seat under (srv `agent_seat::SEAT_META_KEY`). */
export const SEAT_META_KEY = "agent:seat";

export function isSeatRole(role: unknown): role is SeatRole {
    return SEAT_ROLES.some((r) => r.value === role);
}

/** "Tester"; a role this build doesn't know shows as written. */
export function roleLabel(role: string): string {
    return SEAT_ROLES.find((r) => r.value === role)?.label ?? role;
}

const SEAT_HUE: Record<SeatRole, SeatHue> = {
    foreman: "seat-foreman",
    leader: "seat-leader",
    worker: "seat-worker",
    specialist: "seat-specialist",
    platform_tester: "seat-platform-tester",
    analyst: "seat-analyst",
    super: "seat-super",
};

/**
 * The colour a role's tag takes (a `Tag` hue), so a seat reads the same colour on every surface. A role this
 * build doesn't know has none: its tag is neutral and shows the role as written.
 */
export function seatHue(role: string): SeatHue | null {
    return isSeatRole(role) ? SEAT_HUE[role] : null;
}

/** The badge: "Leader · product", or just "Specialist". */
export function seatBadgeText(seat: Pick<SeatSummary, "role" | "qualifier">): string {
    const qualifier = seat.qualifier?.trim();
    return qualifier ? `${roleLabel(seat.role)} · ${qualifier}` : roleLabel(seat.role);
}

/** How many words of an area stand in for it when nobody set a shorter qualifier. */
const SPECIALTY_WORDS = 4;

/** The first clause of an area, at most four words: "Deploys and releases, the updater" is "Deploys and releases". */
function shortArea(area: string | null | undefined): string | null {
    const clause = area?.trim().split(/[,;.]/)[0]?.trim() ?? "";
    if (!clause) return null;
    const words = clause.split(/\s+/);
    return words.length <= SPECIALTY_WORDS ? clause : words.slice(0, SPECIALTY_WORDS).join(" ");
}

/**
 * The specialty in a few words: the qualifier when one is set, otherwise a short form of the area.
 * Null when the seat names neither.
 */
export function specialtyLabel(seat: Pick<SeatSummary, "qualifier" | "area">): string | null {
    const qualifier = seat.qualifier?.trim();
    return qualifier || shortArea(seat.area);
}

/**
 * The words beside the role badge. The badge already shows a qualifier, so this is the short area
 * only when there is no qualifier, and null when that would repeat the badge or there is no area.
 */
export function specialtyBesideBadge(seat: Pick<SeatSummary, "qualifier" | "area">): string | null {
    if (seat.qualifier?.trim()) return null;
    return shortArea(seat.area);
}

/** The full area for a hover, when it says more than the few words already on screen. */
export function specialtyTitle(seat: Pick<SeatSummary, "qualifier" | "area">): string | undefined {
    const area = seat.area?.trim();
    if (!area || specialtyBesideBadge(seat) === area) return undefined;
    return area;
}

/** Who the agent reports to: "the operator", the lead's name, or a lead this machine can't name. */
export function leadName(lead: SeatLead | null | undefined): string {
    if (!lead) return t("seatFormat.theOperator");
    return lead.name?.trim() || t("seatFormat.otherMachine");
}

/** The tile's second line: "reports to Camper · panes, layout, tabs". */
export function seatReportsLine(seat: Pick<SeatSummary, "lead" | "area">): string {
    const area = seat.area?.trim();
    const reports = t("seatFormat.reportsTo", { name: leadName(seat.lead) });
    return area ? `${reports} · ${area}` : reports;
}

/** "also reports to Masty, QTest": the further leads, or null when there are none. */
export function alsoReportsLine(seat: Pick<SeatSummary, "also_leads">): string | null {
    const names = (seat.also_leads ?? []).map((l) => leadName(l));
    return names.length > 0 ? t("seatFormat.alsoReportsTo", { names: names.join(", ") }) : null;
}

/** The header tooltip's line: "Leader · product — reports to the operator — also reports to Masty — agent pane, identity, …". */
export function seatTooltipLine(seat: SeatSummary): string {
    const area = seat.area?.trim();
    const duty = seat.steward ? [t("seatFormat.steward")] : [];
    const parts = [seatBadgeText(seat), ...duty, t("seatFormat.reportsTo", { name: leadName(seat.lead) })];
    const also = alsoReportsLine(seat);
    if (also) parts.push(also);
    if (area) parts.push(area);
    return parts.join(" — ");
}

const optionalText = (v: unknown): string | null => (typeof v === "string" && v.trim() ? v : null);

/**
 * Each agent's seat as it is shown, by agent uid, from `listagents`: the
 * stored seat, or a spawned worker's effective one. A lead is named from the
 * same list; one not in it keeps a null name, which `leadName` words.
 */
export function seatsByAgent(
    defs: readonly { id: string; name: string; seat?: AgentSeat; steward?: boolean }[]
): Map<string, SeatSummary> {
    const names = new Map(defs.map((d) => [d.id, d.name]));
    const seats = new Map<string, SeatSummary>();
    for (const d of defs) {
        if (!d.seat || !isSeatRole(d.seat.role)) continue;
        const leadId = d.seat.lead?.trim();
        const named = (id: string): SeatLead => ({ id, name: optionalText(names.get(id)) ?? (id.includes("@") ? id : null) });
        const alsoIds = (d.seat.also_leads ?? []).map((id) => id.trim()).filter(Boolean);
        seats.set(d.id, {
            role: d.seat.role,
            qualifier: optionalText(d.seat.qualifier),
            // A lead on another machine is named as it was set ("AgentY@narko"), like srv's own summaries.
            lead: leadId ? named(leadId) : null,
            ...(alsoIds.length > 0 ? { also_leads: alsoIds.map(named) } : {}),
            area: optionalText(d.seat.area),
            ...(d.steward ? { steward: true } : {}),
        });
    }
    return seats;
}

/**
 * The seat an agent pane's meta carries (`agent:seat`, seeded by srv at
 * agent.open), or null when it has none or the value can't be read.
 */
export function readSeatMeta(meta: Record<string, unknown> | undefined): SeatSummary | null {
    const raw = meta?.[SEAT_META_KEY];
    if (raw == null || typeof raw !== "object") return null;
    const v = raw as Record<string, unknown>;
    if (!isSeatRole(v.role)) return null;
    let lead: SeatLead | null = null;
    if (v.lead != null && typeof v.lead === "object") {
        const l = v.lead as Record<string, unknown>;
        if (typeof l.id === "string" && l.id) lead = { id: l.id, name: optionalText(l.name) };
    }
    const also: SeatLead[] = [];
    if (Array.isArray(v.also_leads)) {
        for (const item of v.also_leads.slice(0, MAX_ALSO_LEADS)) {
            const l = item as Record<string, unknown> | null;
            if (l && typeof l.id === "string" && l.id) also.push({ id: l.id, name: optionalText(l.name) });
        }
    }
    return {
        role: v.role,
        qualifier: optionalText(v.qualifier),
        lead,
        ...(also.length > 0 ? { also_leads: also } : {}),
        area: optionalText(v.area),
        ...(v.steward === true ? { steward: true } : {}),
    };
}
