// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The agent pane's right-click menu (`AgentViewModel.getBodyContextMenuItems`):
 * Find, Agent History and Quick Fork for the pane's conversation and Shut down, the one act
 * that ends the agent (closing the pane keeps it running), stay at the top; the
 * agent's own settings are under "More", the very last row of the menu, below the pane's
 * "Pin to window tab" (`agentBodyMenuTail`): Seat…, Move to computer…, Container limits…,
 * Personal memory, and the "without asking" toggles ("Starts agents without asking" is
 * its Always allow, taken back here). The pane header has no
 * button of its own (SPEC_DROP_THE_AGENT_STASH_2026_10_24.md, D6). What the pane shows
 * (View) is the eye in the composer's control row, and an agent's bundles are in My Agents.
 */

import { t } from "@/app/i18n/i18n";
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
    /** Opens the conversation's find bar, as its shortcut does (omitted: no bar is mounted, so no Find row). */
    find?: () => void;
    /** The find shortcut, shown beside the row. */
    findShortcut?: string;
    quickFork: () => void;
    /** Shuts the pane's agent down (asks first when something would be lost). */
    shutDown: () => void;
}

/** The agent this menu is for, or undefined: no entry on the history tab itself (nothing to open, and no live agent to
 *  edit) and none before an agent is loaded. */
function menuAgentId(host: Pick<AgentBodyMenuHost, "meta">): string | undefined {
    const agentId = host.meta?.["agentId"] as string | undefined;
    return !agentId || host.meta?.[HISTORY_TAB_FOR_META_KEY] ? undefined : agentId;
}

/** The pane shows a live agent's conversation (not the picker, not a history tab): what the conversation's own menu
 *  layout and the pin-in-the-menu rule are for. */
export function showsConversation(meta: Record<string, unknown> | undefined): boolean {
    return menuAgentId({ meta }) !== undefined;
}

/** The top of the menu: Find, Agent History, Quick Fork, then Shut down. No separator at either end: the menu's builder
 *  puts one between groups, and the menu drops any that would double or dangle. */
export function agentBodyMenuItems(host: AgentBodyMenuHost): ContextMenuItem[] {
    const agentId = menuAgentId(host);
    if (!agentId) return [];
    return [
        ...(host.find ? [{ label: t("pdf.find"), icon: MENU_ICON.find, sublabel: host.findShortcut || undefined, click: host.find }] : []),
        {
            label: t("agentHistory.title"),
            icon: MENU_ICON.history,
            click: () => void openOrFocusHistoryTab({ currentBlockId: host.blockId, agentId }),
        },
        { label: t("agentBodyMenu.quickFork"), icon: MENU_ICON.fork, click: host.quickFork },
        { type: "separator" },
        { label: t("paneClose.shutDown"), icon: MENU_ICON.shutdown, click: host.shutDown },
    ];
}

/** "More": the agent's own settings, the last row of the menu (below "Pin to window tab"). Nothing for a quick-launch
 *  pane, whose agent has no saved definition. */
export function agentBodyMenuTail(host: AgentBodyMenuHost): ContextMenuItem[] {
    const agentId = menuAgentId(host);
    if (!agentId || !host.hasDefinition) return [];
    const agentName = (host.meta?.["agentName"] as string | undefined) || agentId;
    const more: ContextMenuItem[] = [
        {
            label: t("agentBodyMenu.seat"),
            icon: MENU_ICON.seat,
            click: () => host.openModal?.({ kind: "agent-seat", agentId, agentName }),
        },
        ...(host.otherComputers
            ? [
                  {
                      label: t("agentMove.action"),
                      icon: MENU_ICON.moveToComputer,
                      click: () => host.openModal?.({ kind: "agent-move", agentId, agentName }),
                  },
              ]
            : []),
        ...(isContainerAgentMode(host.meta?.["agentMode"])
            ? [
                  {
                      label: t("agentBodyMenu.containerLimits"),
                      icon: MENU_ICON.seat,
                      click: () => host.openModal?.({ kind: "agent-container-limits", agentId, agentName }),
                  },
              ]
            : []),
        { label: t("agentBodyMenu.personalMemory"), icon: MENU_ICON.memory, click: () => void openMemory("personal", { agentId }) },
        { type: "separator" },
        // The card's Always allow, shown and taken back here (spec §4).
        {
            label: t("agentBodyMenu.startsWithoutAsking"),
            type: "checkbox",
            checked: startsAgentsWithoutAsking(agentId),
            click: () => void setStartsAgentsWithoutAsking(agentId, !startsAgentsWithoutAsking(agentId)).catch(() => {}),
        },
        // A Google "Always" can only be given on its card, so the entry is there to take it back.
        ...(usesGoogleWithoutAsking(agentId)
            ? [
                  {
                      label: t("agentBodyMenu.googleWithoutAsking"),
                      type: "checkbox" as const,
                      checked: true,
                      click: () => void setUsesGoogleWithoutAsking(agentId, false).catch(() => {}),
                  },
              ]
            : []),
    ];
    return [{ label: t("filesToolbar.more"), icon: MENU_ICON.more, type: "submenu", submenu: more }];
}
