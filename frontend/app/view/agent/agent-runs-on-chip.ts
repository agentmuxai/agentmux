// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The "runs on <computer>" chip in an agent pane's header (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §3):
// shown once this person has another computer on the LAN, so an agent that runs here says which computer is here. With a saved
// definition the chip is also the way into the Move to computer panel, which the pane's menu offers too; without one it is only
// text (and the header keeps text in the hover card). Pure, so the model only supplies what it knows.

import { t } from "@/app/i18n/i18n";

export interface RunsOnChipInput {
    /** This computer's name when another is on the LAN (`computerChipName`); absent while there is only one. */
    computer: string | undefined;
    /** The pane's agent carries a hand-over mark: it does not run here, and the pane says where it went instead. */
    moved: boolean;
    /** The agent has a saved definition, so it can be moved from here. */
    movable: boolean;
    openMove: () => void;
}

/** The chip, or nothing: the header's text elements for the pane. */
export function runsOnChip(input: RunsOnChipInput): HeaderElem[] {
    if (!input.computer || input.moved) return [];
    return [
        {
            elemtype: "textbutton",
            text: t("agentPane.runsOn", { computer: input.computer }),
            className: "agent-runs-on-chip",
            title: t(input.movable ? "agentPane.runsOnMovable" : "agentPane.runsOnTitle", { computer: input.computer }),
            onClick: input.movable ? () => input.openMove() : undefined,
        },
    ];
}
