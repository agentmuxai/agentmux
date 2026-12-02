// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent pane of an agent that is not here: it was moved to another computer, or handed over and is on its way
 * (docs/specs/SPEC_MOVE_AN_AGENT_TO_ANOTHER_COMPUTER_2026_11_24.md §6). It says where the agent went and since when, and
 * mounts the same panel My Agents shows, whose button brings it back. The pane that follows the agent's runtime row swaps
 * this in while the row carries the hand-over mark and swaps the conversation back when the mark is cleared.
 */

import type { JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import type { HandoverSummary } from "@/types/rpc/HandoverSummary";
import { AgentMovePanel } from "./components/AgentMovePanel";
import { bringBackKind } from "./components/my-agents-move";

export interface AgentMovedPaneProps {
    agentId: string;
    name: string;
    handover: HandoverSummary;
}

export const AgentMovedPane = (props: AgentMovedPaneProps): JSX.Element => {
    const title = () =>
        bringBackKind(props.handover.state) === "moved"
            ? t("agentMoved.title", { computer: props.handover.to.trim() || t("agentCard.anotherComputer") })
            : t("agentMoved.handedOver");
    const since = () => t("agentMoved.since", { when: new Date(props.handover.at_ms).toLocaleString() });
    return (
        <div class="agent-moved-pane" data-testid="agent-moved-pane">
            <div class="agent-moved-pane-title">{title()}</div>
            <div class="agent-moved-pane-when">{since()}</div>
            <AgentMovePanel agentId={props.agentId} agentName={props.name} handover={props.handover} />
        </div>
    );
};

AgentMovedPane.displayName = "AgentMovedPane";
