// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { openDestination } from "@/app/deeplinks/open";

/** The pane meta that selects the Drone pane's section: Drones (its default) or Runs. */
export const DRONE_SECTION_META_KEY = "drone:section";

/** The pane meta that asks a Drone pane to open a saved drone; the pane clears it once the graph is shown. */
export const DRONE_OPEN_META_KEY = "drone:open";

/** The pane meta that asks a Drone pane's Runs view to open one run (or old job/trigger id); cleared once selected. */
export const DRONE_JOB_META_KEY = "drone:job";

/** The drone id in a pane's meta, or null when none is asked for. */
export function droneOpenRequest(meta: Record<string, unknown> | null | undefined): string | null {
    const id = meta?.[DRONE_OPEN_META_KEY];
    return typeof id === "string" && id ? id : null;
}

/** The job id in a pane's meta, or null when none is asked for. */
export function droneJobRequest(meta: Record<string, unknown> | null | undefined): string | null {
    const id = meta?.[DRONE_JOB_META_KEY];
    return typeof id === "string" && id ? id : null;
}

/** Opens the Drone pane (this tab's, or a new one) with this drone's graph on the canvas, through the resolver (R15):
 *  `agentmux://drone/graph/<id>`. An id a link can't carry opens the Drone pane as it is. */
export async function openDroneGraph(droneId: string): Promise<void> {
    const person = { source: { kind: "person", via: "click" } } as const;
    const out = await openDestination({ view: "drone", place: "graph", values: { drone: droneId } }, person);
    if (out.outcome === "refused" && out.reason?.code === "invalid_link") await openDestination({ view: "drone" }, person);
}

/** Switches the Drone pane (this tab's, or a new one) to its Runs section and opens this run (or old job/trigger id),
 *  through the resolver (R15): `agentmux://drone/run/<run>`. An id a link can't carry opens the Drone pane as it is.
 *  `originBlockId` is the Drone pane the click came from, so a second Drone pane stays in its own pane. */
export async function openDroneJob(jobId: string, originBlockId?: string): Promise<void> {
    const options = {
        source: { kind: "person", via: "click" } as const,
        ...(originBlockId ? { target: { kind: "pane" as const, blockId: originBlockId } } : {}),
    };
    const out = await openDestination({ view: "drone", place: "run", values: { run: jobId } }, options);
    if (out.outcome === "refused" && out.reason?.code === "invalid_link") await openDestination({ view: "drone" }, options);
}
