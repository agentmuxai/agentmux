// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The notice's way to the programs a Shut down left running: the Fleet pane lists them and stops them. */

import { openViewForPerson } from "@/app/deeplinks/open-view";
import { t } from "@/app/i18n/i18n";
import { setNotificationAction } from "@/app/notification/usenotification";
import type { QuitSummary } from "../commands/global/quit";

/** The button that opens Fleet, when programs of the agent in `blockId` go on. */
export function keptProgramsActions(blockId: string, summary: QuitSummary | undefined): NotificationActionType[] | undefined {
    if (!summary?.kept_programs?.length) return undefined;
    const actionKey = `kept-programs:${blockId}`;
    setNotificationAction(actionKey, () => void openViewForPerson("swarm"));
    return [{ label: t("shutDownAgent.openFleet"), actionKey }];
}
