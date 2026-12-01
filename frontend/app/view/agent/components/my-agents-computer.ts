// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Where an agent runs, as the My Agents list says it (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §3):
// the computer's name on every tile once this person has another computer on the LAN, and `Moved to <computer>` for an
// agent that was handed over or moved. Pure, so the list's component only decides where each goes.

import { t } from "@/app/i18n/i18n";
import type { HandoverSummary } from "@/types/rpc/HandoverSummary";
import type { LanInstance } from "@/types/rpc/LanInstance";

/** The marks the backend writes (crates/srv-core/src/registry/def_schema.rs `Handover`). */
const HANDED_OVER = "handed_over";
const MOVED = "moved";

/** Whether a computer other than this one is on the LAN: the chip says nothing useful while there is only one. */
export function hasOtherComputer(peers: readonly Pick<LanInstance, "hostname">[], localName: string): boolean {
    const local = localName.trim().toLowerCase();
    return peers.some((p) => p.hostname.trim() !== "" && p.hostname.trim().toLowerCase() !== local);
}

/** The computer's name for the chip on a tile: this computer's, or nothing while no other computer is paired. */
export function computerChipName(peers: readonly Pick<LanInstance, "hostname">[], localName: string): string | undefined {
    const name = localName.trim();
    return name !== "" && hasOtherComputer(peers, name) ? name : undefined;
}

/** What the tile reads for an agent that went elsewhere: where, in a few words. */
export function handoverLabel(h: HandoverSummary): string {
    const to = h.to.trim();
    if (h.state === MOVED) return t("agentCard.movedTo", { computer: to || t("agentCard.anotherComputer") });
    if (h.state === HANDED_OVER && (to === "" || to === "a file")) return t("agentCard.handedOverToFile");
    if (h.state === HANDED_OVER) return t("agentCard.handedOverTo", { computer: to });
    return t("agentCard.handedOver");
}

/** The tooltip on the label: the label whole, and what it means for the agent here. */
export function handoverDetail(h: HandoverSummary): string {
    // The label first, whole: the tag cuts a long computer name with an ellipsis.
    return `${handoverLabel(h)}. ${h.state === MOVED ? t("agentCard.movedDetail") : t("agentCard.handedOverDetail")}`;
}
