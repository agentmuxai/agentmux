// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { openViewForPerson } from "@/app/deeplinks/open-view";

/** Opens the Move in pane ("Bring your history in") for the person, through the resolver (R15). */
export function openMoveIn(): Promise<void> {
    return openViewForPerson("move-in");
}
