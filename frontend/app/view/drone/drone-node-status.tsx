// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A canvas node's live run status (SPEC_FACTORY_FLOW_LIVE_GRAPH_2026_12_19.md §5 step 3): the words under
// its header while a run touches it, from the drone-run-state store's per-block status. Nothing draws
// while the drone is idle.

import { Show } from "solid-js";

import { t } from "@/app/i18n/i18n";
import type { BlockRunStatus } from "@/app/store/drone-run-state-store";

const NODE_STATUS_KEYS: Record<BlockRunStatus, string> = {
    pending: "drone.nodeStatus.pending",
    running: "drone.nodeStatus.running",
    waiting: "drone.nodeStatus.waiting",
    "waiting-for-slot": "drone.nodeStatus.waitingForSlot",
    "waiting-on-person": "drone.nodeStatus.waitingOnPerson",
    "needs-attention": "drone.nodeStatus.needsAttention",
    done: "drone.nodeStatus.done",
    error: "drone.nodeStatus.error",
    skipped: "drone.nodeStatus.skipped",
};

/** A node's live run status in words, with its loop pass when the guard has sent the run round again. */
function nodeStatusWords(status: BlockRunStatus, iteration: number | undefined): string {
    const words = t(NODE_STATUS_KEYS[status]);
    return iteration !== undefined && iteration > 1 ? `${words} · ${t("drone.nodeStatus.loop", { n: iteration })}` : words;
}

/** The status row under a canvas node's header; renders nothing when the block has no live status. */
export function NodeStatusBadge(props: { status: BlockRunStatus | undefined; iteration: number | undefined }) {
    return (
        <Show when={props.status}>
            {(status) => (
                <div class="drone-node-statusrow">
                    <span class={`drone-node-status drone-node-status--${status()}`} data-node-status={status()}>
                        {nodeStatusWords(status(), props.iteration)}
                    </span>
                </div>
            )}
        </Show>
    );
}
