// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent pane's right-click menu (`AgentViewModel.getBodyContextMenuItems`):
 * Agent History and Quick Fork for the pane's conversation and Shut down, the one act
 * that ends the agent (closing the pane keeps it running), stay at the top; the
 * agent's own settings are under "More": Seat…, Move to computer…, Container limits…,
 * Personal memory, and the "without asking" toggles ("Starts agents without asking" is
 * its Always allow, taken back here). The pane header has no
 * button of its own (SPEC_DROP_THE_AGENT_STASH_2026_10_24.md, D6). What the pane shows
 * (View) is the eye in the composer's control row, and an agent's bundles are in My Agents.
 */

import type { ModalLayerRequest } from "@/app/element/modal-layer";
import { MENU_ICON } from "@/app/util/menu-icons";
import { setStartsAgentsWithoutAsking, setUsesGoogleWithoutAsking, startsAgentsWithoutAsking, usesGoogleWithoutAsking } from "@/app/store/agent-grants";
import { openMemory } from "@/app/store/section-panes";
import { HISTORY_TAB_FOR_META_KEY, openOrFocusHistoryTab } from "./open-history-tab";
import { isContainerAgentMode } from "@/util/runtime-kind";

export interface AgentBodyMenuHost {
    blockId: string;
    meta: Record<string, unknown> | undefined;
    /** The pane's agent has a saved definition; a quick-launch pane (its id is a provider key) has none. */
    hasDefinition: boolean;
    /** Another computer is on the LAN, so the agent can be moved to it (omitted: none). */
    otherComputers?: boolean;
    /** Opens a modal in the pane's own layer; null while the pane's view isn't mounted. */
    openModal: ((req: ModalLayerRequest) => void) | null;
    quickFork: () => void;
    /** Shuts the pane's agent down (asks first when something would be lost). */
    shutDown: () => void;
}

export function agentBodyMenuItems(host: AgentBodyMenuHost): ContextMenuItem[] {
    const agentId = host.meta?.["agentId"] as string | undefined;
    // No entry on the history tab itself (nothing to open, and no live agent to
    // edit) and none before an agent is loaded.
    if (!agentId || host.meta?.[HISTORY_TAB_FOR_META_KEY]) return [];
    const items: ContextMenuItem[] = [
        {
            label: "Agent History",
            icon: MENU_ICON.history,
            click: () => void openOrFocusHistoryTab({ currentBlockId: host.blockId, agentId }),
        },
        { label: "Quick Fork", icon: MENU_ICON.fork, click: host.quickFork },
    ];
    // The agent's own settings hang off the saved definition; they sit under "More" so the top level keeps the three things done most.
    if (host.hasDefinition) {
        const agentName = (host.meta?.["agentName"] as string | undefined) || agentId;
        const more: ContextMenuItem[] = [
            {
                label: "Seat…",
                icon: MENU_ICON.seat,
                click: () => host.openModal?.({ kind: "agent-seat", agentId, agentName }),
            },
            ...(host.otherComputers
                ? [
                      {
                          label: "Move to computer…",
                          icon: MENU_ICON.moveToComputer,
                          click: () => host.openModal?.({ kind: "agent-move", agentId, agentName }),
                      },
                  ]
                : []),
            ...(isContainerAgentMode(host.meta?.["agentMode"])
                ? [
                      {
                          label: "Container limits…",
                          icon: MENU_ICON.seat,
                          click: () => host.openModal?.({ kind: "agent-container-limits", agentId, agentName }),
                      },
                  ]
                : []),
            { label: "Personal memory", icon: MENU_ICON.memory, click: () => void openMemory("personal", { agentId }) },
            { type: "separator" },
            // The card's Always allow, shown and taken back here (spec §4).
            {
                label: "Starts agents without asking",
                type: "checkbox",
                checked: startsAgentsWithoutAsking(agentId),
                click: () => void setStartsAgentsWithoutAsking(agentId, !startsAgentsWithoutAsking(agentId)).catch(() => {}),
            },
            // A Google "Always" can only be given on its card, so the entry is there to take it back.
            ...(usesGoogleWithoutAsking(agentId)
                ? [
                      {
                          label: "Uses Google without asking",
                          type: "checkbox" as const,
                          checked: true,
                          click: () => void setUsesGoogleWithoutAsking(agentId, false).catch(() => {}),
                      },
                  ]
                : []),
        ];
        items.push({ type: "separator" }, { label: "More", icon: MENU_ICON.more, type: "submenu", submenu: more });
    }
    items.push({ type: "separator" }, { label: "Shut down", icon: MENU_ICON.shutdown, click: host.shutDown }, { type: "separator" });
    return items;
}
