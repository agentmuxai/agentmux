// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Start and Open on the Atlas's list of stopped agents: when srv refuses, the person is told why. Both calls resolve
 *  to srv's reason (agent-runtime-live.ts), and the Atlas has to show it. */

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

const WHY = "memory is nearly full, so Old was not started";
const live = vi.hoisted(() => ({ start: vi.fn(), open: vi.fn() }));
const pushed = vi.hoisted(() => [] as unknown[]);
vi.mock("@/app/store/flash-notifications", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    pushNotification: (n: unknown) => void pushed.push(n),
}));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: vi.fn(async () => true) }));
vi.mock("@/app/store/agent-runtime-live", () => ({ openAgentInActiveTab: live.open, startAgent: live.start, sharedAgentRuntime: vi.fn() }));
vi.mock("@/app/store/contextmenu", () => ({ ContextMenuModel: { showContextMenu: vi.fn() } }));
vi.mock("./atlas-work-store", () => ({ useAtlasTasks: () => () => [], useAtlasWork: () => () => null }));
vi.mock("@/app/element/link-destinations", () => ({ openTaskLink: vi.fn(async () => {}) }));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { buildAtlasGraph, type AtlasAgent, type AtlasMachine } from "./atlas-graph";
import type { AtlasData } from "./atlas-model";
import { AtlasView } from "./atlas-view";

const desk: AtlasMachine = { key: "local", title: "desk", badge: "this machine", platform: null, stale: false, seenAtMs: null };
const old = {
    key: "local/Old", name: "Old", provider: "claude", state: "stopped", line: null, machine: "local", agentId: "id-Old", seat: null,
    contextTokens: null, currentTool: null, blockId: null, runtimeId: "r1", remote: false, stale: false,
} as AtlasAgent;

function show() {
    const [none] = createSignal<Set<string>>(new Set());
    const data = {
        graph: () => buildAtlasGraph([desk], [old], {}),
        model: {
            selectedBlockIdsAtom: none, otherInstancesAtom: () => null, fleetActionInFlightAtom: () => false, lastFleetResultAtom: () => null,
            fleetTargets: () => new Map(), setManySelected: vi.fn(), toggleSelected: vi.fn(), selectAll: vi.fn(), clearSelection: vi.fn(),
        },
        swarm: {
            tree: () => [], shownSelectableKeys: () => [],
            filter: {
                text: () => "", setText: () => {}, clear: () => {}, query: () => ({ words: [], scope: "both" }), shown: () => null,
                stopped: () => [], counts: () => ({ shown: 1, total: 1 }),
            },
        },
        agents: () => new Map([[old.key, old]]),
        machines: () => new Map([[desk.key, desk]]),
        flows: () => [],
        cloudUnavailable: () => false,
    } as unknown as AtlasData;
    const ctx = { meta: () => ({}), setMeta: vi.fn(async () => {}), visibility: () => "active" } as unknown as PaneTabHostContext;
    return render(() => <AtlasView data={data} ctx={ctx} />);
}

beforeEach(() => {
    pushed.length = 0;
    live.start.mockReset().mockResolvedValue(WHY);
    live.open.mockReset().mockResolvedValue(WHY);
});
afterEach(cleanup);

it.each([["Start", live.start], ["Open", live.open]] as const)("%s on a stopped agent says why srv refused it", async (label, call) => {
    const view = show();
    fireEvent.click(view.getByText(/1 stopped/));
    fireEvent.click(view.getByRole("button", { name: label }));
    await waitFor(() => expect(call).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(pushed).toEqual([expect.objectContaining({ title: `Couldn't ${label.toLowerCase()} Old`, message: WHY })]));
});
