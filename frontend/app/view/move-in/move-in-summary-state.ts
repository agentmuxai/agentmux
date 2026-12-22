// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The Move in summary's data and actions (§14.1): the environment, Vault requests, ongoing mode, and the
 *  start/open actions. Kept apart from the pane so the panel's own state stays small. */

import { openKanbanBoard } from "@/app/deeplinks/open-view";
import { startAgent } from "@/app/store/agent-runtime-live";
import { setBlockMeta } from "@/app/store/block-meta";
import { WorkspaceService } from "@/app/store/services";
import { createSignal } from "solid-js";
import { post } from "./move-in-http";
import type { SummaryAgent, SummaryOngoing, SummaryOngoingStore } from "./move-in-environment";

/** A tab Move in opened for an approved agent (§14.1). */
export type OpenedTab = {
    proposedId: string;
    definitionId: string;
    agentName: string;
    workspaceId: string;
    tabId: string;
    blockId: string;
    createdMs: number;
};

/** The "Move in" board and cards Move in seeded (§14.1). */
export type SeededBoard = {
    boardId: string;
    slug: string;
    name: string;
    createdMs: number;
    tasks: { workId: string; number: number | null; title: string; kind: string; proposedId: string | null }[];
};

/** The ready environment record a plan carries (§14.1). */
export type MoveInEnvironment = {
    version: number;
    planId: string;
    createdMs: number;
    tabs: OpenedTab[];
    board: SeededBoard | null;
};

/** One Vault request for a withheld secret (§7.5, §14.1). */
export type VaultRequestRecord = {
    id: string;
    secretId: string;
    kind: string;
    label: string;
    why: string;
    tool: string;
    sessionId: string;
    path: string;
    line: number;
    status: string;
    requestedMs: number;
    answeredMs: number | null;
    entryId: string | null;
};

async function vaultAction(
    planId: string,
    requestId: string,
    action: "defer" | "resume" | "dismiss",
): Promise<VaultRequestRecord[]> {
    const answer = await post<{ ok: true; requests: VaultRequestRecord[] }>("/api/v1/move-in/vault/action", {
        planId,
        requestId,
        action,
    });
    return answer.requests;
}

async function ongoingAction(
    action: "status" | "start" | "extend" | "stop" | "toggleStore",
    body: { planId?: string; tool?: string; enabled?: boolean; days?: number } = {},
): Promise<{ ongoing: SummaryOngoing | null; stores: SummaryOngoingStore[] }> {
    const answer = await post<{ ok: true; ongoing: SummaryOngoing | null; stores: SummaryOngoingStore[] }>(
        "/api/v1/move-in/ongoing",
        { action, ...body },
    );
    return { ongoing: answer.ongoing ?? null, stores: answer.stores ?? [] };
}

/** Clear the held meta on the agent's tab pane (as the card's own Start does) and show that tab. */
async function clearHeldAndShowTab(env: MoveInEnvironment | null, agent: SummaryAgent): Promise<void> {
    const tab = env?.tabs.find((t) => t.proposedId === agent.proposedId);
    if (!tab) return;
    await setBlockMeta(tab.blockId, {
        "moveIn:held": null,
        "agent:desired": "running",
    } as unknown as MetaType).catch(() => {});
    await WorkspaceService.SetActiveTab(tab.workspaceId, tab.tabId).catch(() => {});
}

export function useSummaryState(planId: () => string, setError: (value: string | null) => void) {
    const [environment, setEnvironment] = createSignal<MoveInEnvironment | null>(null);
    const [vaultRequests, setVaultRequests] = createSignal<VaultRequestRecord[]>([]);
    const [ongoing, setOngoing] = createSignal<SummaryOngoing | null>(null);
    const [ongoingStores, setOngoingStores] = createSignal<SummaryOngoingStore[]>([]);

    async function refreshSummary(id = planId()): Promise<void> {
        if (!id) return;
        try {
            const answer = await post<{
                ok: true;
                environment?: MoveInEnvironment | null;
                vaultRequests?: VaultRequestRecord[];
                ongoing?: SummaryOngoing | null;
            }>("/api/v1/move-in/status", { planId: id });
            if (answer.environment !== undefined) setEnvironment(answer.environment);
            if (answer.vaultRequests) setVaultRequests(answer.vaultRequests);
            if (answer.ongoing !== undefined) setOngoing(answer.ongoing);
        } catch {
            // The summary refreshes quietly; the panel's own actions report their errors.
        }
    }

    async function refreshOngoing(): Promise<void> {
        try {
            const answer = await ongoingAction("status");
            setOngoing(answer.ongoing);
            setOngoingStores(answer.stores);
        } catch {
            // Ongoing mode is optional; a missing status leaves the toggle off.
        }
    }

    function applyCreate(result: { environment?: MoveInEnvironment | null; environmentNotes?: string[] }): void {
        if (result.environment !== undefined) setEnvironment(result.environment ?? null);
        if (result.environmentNotes && result.environmentNotes.length > 0) setError(result.environmentNotes.join(" · "));
        void refreshSummary();
    }

    async function startCreatedAgent(agent: SummaryAgent): Promise<void> {
        const reason = await startAgent({ agent_id: agent.definitionId, name: agent.name });
        if (reason) {
            setError(reason);
            return;
        }
        await clearHeldAndShowTab(environment(), agent);
        await refreshSummary();
    }

    async function changeOngoing(
        action: "start" | "extend" | "stop" | "toggleStore",
        extras: { tool?: string; enabled?: boolean; days?: number } = {},
    ): Promise<void> {
        try {
            const answer = await ongoingAction(action, { planId: planId(), ...extras });
            setOngoing(answer.ongoing);
            setOngoingStores(answer.stores);
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
        }
    }

    async function changeVault(requestId: string, action: "defer" | "resume" | "dismiss"): Promise<void> {
        try {
            setVaultRequests(await vaultAction(planId(), requestId, action));
        } catch (e) {
            setError(String(e instanceof Error ? e.message : e));
        }
    }

    const openBoard = (slug: string) => {
        void openKanbanBoard(slug);
    };

    const clear = () => {
        setEnvironment(null);
        setVaultRequests([]);
    };

    return {
        environment,
        vaultRequests,
        ongoing,
        ongoingStores,
        setEnvironment,
        setVaultRequests,
        setOngoing,
        refreshSummary,
        refreshOngoing,
        applyCreate,
        startCreatedAgent,
        changeOngoing,
        changeVault,
        openBoard,
        clear,
    };
}
