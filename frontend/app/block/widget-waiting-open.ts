// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where `waiting.open` takes the person (widget-waiting.ts). It only shows a place. The status bar's own row does more
 * for a person's click there: an agent with no pane is opened, which starts it (`goToAttention`). A widget's click must
 * never start an agent, answer, allow, sign in or move an account, so this does not go through that path: a pane that is
 * not on screen anywhere is answered from the list of agents instead.
 */

import { openViewForPerson } from "@/app/deeplinks/open-view";
import { isFailure } from "@/app/selection/selection-machine";
import type { SummaryClick } from "@/app/statusbar/summary";
import { goToAnswerPlace } from "@/app/statusbar/summary-go";
import { revealBlock } from "@/app/util/reveal-block";
import { openVaultAt } from "@/app/view/vault/open-vault";
import { BridgeError, ERR } from "./widget-bridge";

/** Every agent, running or not, is found here. */
const AGENTS_VIEW = "swarm";

export async function showWaitingPlace(click: SummaryClick): Promise<void> {
    switch (click.to) {
        case "pane": {
            const shown = await revealBlock(click.item.blockId, { source: "attention", quiet: true });
            // Superseded: the person went somewhere else meanwhile, so they are left there.
            if (isFailure(shown) && shown.reason !== "superseded") await openViewForPerson(AGENTS_VIEW);
            return;
        }
        case "vault":
            return openVaultAt(click.id);
        case "app":
            return goToAnswerPlace(click.kind, click.key);
        case "kanban":
            return openViewForPerson("kanban");
        case "swarm":
            return openViewForPerson(AGENTS_VIEW);
    }
}

/** Runs `act` only while a click of the person counts; a click in the widget's frame counts for the app too. With no proof
 *  of a click, a browser that doesn't say included, nothing moves. */
export function onlyFromAClick<T>(what: string, act: () => Promise<T>, activation: Pick<UserActivation, "isActive"> | undefined = navigator.userActivation): Promise<T> {
    if (activation?.isActive !== true) return Promise.reject(new BridgeError(ERR.UNAVAILABLE, `${what} only from a click`));
    return act();
}
