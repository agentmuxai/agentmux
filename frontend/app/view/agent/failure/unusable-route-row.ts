// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The failure of a saved model route srv can't use ends when the person picks a model. No process may have started for it,
 * so nothing else would take it off: the pick clears the stored failure, and the pane takes its row down when it is cleared.
 */

import { createEffect, on, type Accessor } from "solid-js";
import { isUnusableRoute } from "@/app/store/agent-unavailable";
import { setBlockMeta } from "@/app/store/block-meta";
import { getBlockMetaKeyAtom } from "@/app/store/global";
import type { PaneFailure } from "@/app/store/agent-pane-state/types";
import { clearFailure } from "./failure-writer";

/** Called once a model has been picked for the pane's agent. */
export async function dropUnusableRouteFailure(blockId: string): Promise<void> {
    if (!isUnusableRoute(getBlockMetaKeyAtom(blockId, "agent:last_failure")())) return;
    await setBlockMeta(blockId, { "agent:last_failure": null }).catch(() => {});
}

/** Take the pane's row down when the stored failure it shows is cleared or replaced. */
export function watchUnusableRouteRow(blockId: string, model: Parameters<typeof clearFailure>[0], failure: Accessor<PaneFailure | null>) {
    const stored = getBlockMetaKeyAtom(blockId, "agent:last_failure");
    createEffect(
        on(
            stored,
            (now) => {
                if (!isUnusableRoute(now) && isUnusableRoute(failure()?.data)) {
                    clearFailure(model, { reason: "retracted", onlyCode: "route_refused" });
                }
            },
            { defer: true },
        ),
    );
}
