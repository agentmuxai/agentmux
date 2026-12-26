// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The memory passes of the Move in dreaming panel: their records, their calls and how a state is drawn. */

import { post } from "./move-in-http";

/** The tag tone for a dreaming pass state: done, waiting/running, or needs a look. */
export function dreamTone(state: string): "ok" | "warn" | "neutral" {
    if (state === "applied" || state === "partly_applied") return "ok";
    if (state === "ready" || state === "queued" || state === "running" || state === "checking") return "warn";
    return "neutral";
}

/** The state's dictionary key: a Dreams state `partly_applied` becomes `partly-applied` (keys allow no underscore). */
export function dreamStateKey(state: string): string {
    return "moveIn.dream.state." + state.replace(/_/g, "-");
}

/** A small icon so a pass state reads without relying on the tag's colour alone, in every theme. */
export function dreamIcon(state: string): string | undefined {
    switch (state) {
        case "applied":
        case "partly_applied":
            return "circle-check";
        case "ready":
            return "hourglass-half";
        case "queued":
            return "clock";
        case "running":
        case "checking":
            return "spinner";
        case "refused":
            return "ban";
        case "rejected":
            return "xmark";
        case "reverted":
            return "rotate-left";
        case "held":
            return "pause";
        case "failed":
            return "triangle-exclamation";
        default:
            return undefined;
    }
}

/** What a memory pass is estimated to read and cost (§10, §12). */
export type DreamEstimate = {
    sessions: number;
    sessionsFound: number;
    messages: number;
    trustedBytes: number;
    tokens: number;
    passes: number;
    costLowUsd: number | null;
    costHighUsd: number | null;
};

/** One operation a memory pass proposes, as the panel shows it. */
export type DreamOp = { op: string; file: string; reason: string; flags: string[]; applied: boolean };

/** What the checker said about a pass's operations. */
export type DreamChecks = { approved?: number; refused?: number; unchecked?: number };

/** One created agent's dreaming job and its latest pass (§10). */
export type DreamJob = {
    proposedId: string;
    domainId: string;
    agentName: string;
    agentId: string;
    workspace: string;
    private: boolean;
    sessions: number;
    missingSessions: number;
    estimate: DreamEstimate;
    dreamId: string | null;
    state: string;
    holdReason: string;
    error: string;
    model: string;
    inputTokens: number;
    outputTokens: number;
    costUsd: number | null;
    capsHit: string[];
    ops: DreamOp[];
    checks: DreamChecks;
    reason: string | null;
    canRun: boolean;
    canApply: boolean;
    canRevert: boolean;
};

/** The Dreams route an estimate was priced at, and the jobs for the plan's created agents. */
export type Dreaming = {
    version: number;
    planId: string;
    updatedMs: number;
    route: { via: string; model: string; priced: boolean };
    jobs: DreamJob[];
};

export type DreamSkip = { proposedId: string; name: string; reason: string };
export type DreamStart = { dreaming: Dreaming | null; started: { proposedId: string; name: string; dreamId: string }[]; skipped: DreamSkip[] };

/** A pass that is still running: the panel keeps refreshing while one is. */
export function dreamActive(job: DreamJob): boolean {
    return job.state === "queued" || job.state === "running" || job.state === "checking";
}

/** The plan's dreaming jobs and their estimates; builds the record when it is not there yet. */
export async function loadDreaming(planId: string): Promise<Dreaming | null> {
    const answer = await post<{ ok: true; dreaming?: Dreaming | null }>("/api/v1/move-in/dreams", { planId });
    return answer.dreaming ?? null;
}

/** The latest pass states of one plan from the read-only status route, for polling while a pass is running. */
export async function loadDreamingStatus(planId: string): Promise<Dreaming | null> {
    const answer = await post<{ ok: true; dreaming?: Dreaming | null }>("/api/v1/move-in/status", { planId });
    return answer.dreaming ?? null;
}

/** Queue memory passes for one created agent (or all, with an empty id). */
export async function startDreams(planId: string, proposedId: string): Promise<DreamStart> {
    const answer = await post<{ ok: true; dreaming?: Dreaming | null; started?: DreamStart["started"]; skipped?: DreamSkip[] }>(
        "/api/v1/move-in/dream",
        { planId, proposedId },
    );
    return { dreaming: answer.dreaming ?? null, started: answer.started ?? [], skipped: answer.skipped ?? [] };
}

/** Apply, reject or undo one pass from the panel. */
export async function dreamAction(planId: string, proposedId: string, action: "apply" | "reject" | "revert"): Promise<Dreaming | null> {
    const answer = await post<{ ok: true; dreaming?: Dreaming | null }>("/api/v1/move-in/dream/action", { planId, proposedId, action });
    return answer.dreaming ?? null;
}
