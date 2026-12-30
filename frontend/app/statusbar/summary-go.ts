// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What a row's button does (docs/specs/SPEC_STATUS_BAR_COMPACT_SUMMARY_AND_VAULT_REQUESTS_2026_11_15.md §2): a pane is
 * revealed (`goToAttention`, the one reveal path), a Vault request goes to its card in its agent's pane or opens the
 * Vault's Requests list at it, the Kanban's row opens the Kanban, and a request that belongs to no pane goes to where its
 * kind is answered (`KIND_PLACES`).
 */

import { attentionClick, goToAttention } from "@/app/notification/attention-go";
import { openVersionPanel } from "@/app/store/app-update";
import { openViewForPerson } from "@/app/deeplinks/open-view";
import { isFailure } from "@/app/selection/selection-machine";
import { isInAWindow, revealBlock } from "@/app/util/reveal-block";
import { sayIfNotOpened } from "@/app/element/link-failed";
import { openKanbanTask } from "@/app/util/open-kanban-task";
import { openSettingsAt } from "@/app/view/settings/open-settings";
import { openVaultAt } from "@/app/view/vault/open-vault";
import type { SummaryClick } from "./summary";
import { KIND_PLACES, type AnswerPlace } from "./summary-kinds";

/** The Settings section that answers a request of each kind; the upgrade and the Vault have their own place, and a desktop request
 *  is answered in its own prompt (Settings holds only the global switch), so it goes to the Swarm until srv names its pane. */
const SETTINGS_SECTION: Partial<Record<AnswerPlace, string>> = {
    connections: "devices",
    widgets: "widgets",
};

/** Shows where a request with no pane of its own is answered. A widget's click comes here too, so it only ever shows a place. */
export async function goToAnswerPlace(kind: string, key: string): Promise<void> {
    const place = KIND_PLACES[kind]?.answer ?? "pane";
    if (place === "upgrade") {
        openVersionPanel();
        return;
    }
    if (place === "vault") return openVaultAt(key);
    const section = SETTINGS_SECTION[place];
    if (section) return openSettingsAt(section);
    // A kind answered in a pane, announced with no pane: the Swarm is where every agent can be found.
    return openViewForPerson("swarm");
}

/** Shows the Vault request `id`: in its agent's `pane`, where its card is, while a window shows that pane; else in the
 *  Vault's Requests list. A parked agent's pane is on no screen, and the agent is not opened for this. A widget's click
 *  comes here too, so it only ever shows a place. */
export async function goToVaultRequest(id: string, pane?: string): Promise<void> {
    const isNewest = attentionClick();
    const inAWindow = !!pane && (await isInAWindow(pane));
    // The person went somewhere else while that was looked up, so they are left there.
    if (!isNewest()) return;
    if (pane && inAWindow) {
        const shown = await revealBlock(pane, { source: "attention", quiet: true });
        // Superseded: the person went somewhere else meanwhile, so they are left there.
        if (!isFailure(shown) || shown.reason === "superseded") return;
    }
    return openVaultAt(id);
}

/** Takes the person to what `click` names; resolves once the pane is shown. */
export async function goToSummaryRow(click: SummaryClick): Promise<void> {
    switch (click.to) {
        case "pane":
            return goToAttention(click.item);
        case "vault":
            return goToVaultRequest(click.id, click.pane);
        case "swarm":
            return openViewForPerson("swarm");
        case "kanban": {
            const task = click.task;
            if (!task) return openViewForPerson("kanban");
            const href = task.board ? `agentmux://kanban/board/${task.board}/task/${task.number}` : `agentmux://task/${task.number}`;
            return sayIfNotOpened(href, openKanbanTask(task));
        }
        case "app":
            return goToAnswerPlace(click.kind, click.key);
    }
}
