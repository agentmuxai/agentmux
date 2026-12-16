// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the turn gate says of one Swarm row (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md §5, §6), in `shadow` and in `enforce`:
 * "Marked" on an agent that a message AgentMux could not prove reached, with the mode in its tooltip; and "MuxAPI only" on an agent whose
 * own tools the gate does not hold (only Claude Code's are held), so a person does not read the gate as covering them. Nothing when the
 * gate is off, and nothing on an agent it covers that is not marked.
 */

import { Show, type JSX } from "solid-js";
import { Tag } from "@/app/element/ui/Tag";
import { t } from "@/app/i18n/i18n";
import { gateCoversOwnTools, isTurnGateMarked, turnGateMode, type TurnGateMode } from "@/app/store/turn-gate-state";

/** The chip's words and tooltip for one row, or none. */
export function gateNote(mode: TurnGateMode, marked: boolean, provider: string | null | undefined): { label: string; title: string; tone: "warn" | "neutral" } | null {
    if (mode === "off") return null;
    if (marked) {
        return { label: t("swarm.gate.marked"), title: t(mode === "enforce" ? "swarm.gate.markedEnforce" : "swarm.gate.markedShadow"), tone: "warn" };
    }
    if ((provider ?? "").trim() && !gateCoversOwnTools(provider)) {
        return { label: t("swarm.gate.muxapiOnly"), title: t(mode === "enforce" ? "swarm.gate.muxapiOnlyEnforce" : "swarm.gate.muxapiOnlyShadow"), tone: "neutral" };
    }
    return null;
}

export function GateChip(props: { blockId: string; provider: string | null | undefined }): JSX.Element {
    const note = () => gateNote(turnGateMode(), isTurnGateMarked(props.blockId), props.provider);
    return (
        <Show when={note()}>
            {(n) => (
                <span data-testid="swarm-gate-chip">
                    <Tag tone={n().tone} title={n().title}>
                        {n().label}
                    </Tag>
                </span>
            )}
        </Show>
    );
}
