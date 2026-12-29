// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Swarm Supervisor, as the frontend reads it: a pane's mode
 * (`supervisor:mode`) and the run state srv writes after every decision
 * (`supervisor:state`). srv owns both; the frontend sets the mode only through
 * `supervisor.set-mode`. docs/specs/SPEC_SWARM_SUPERVISOR_2026_10_16.md; every harness since
 * docs/specs/SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md.
 */

import type { SupervisorMode } from "@/types/rpc/SupervisorMode";
import type { SupervisorState } from "@/types/rpc/SupervisorState";

export const META_SUPERVISOR_MODE = "supervisor:mode";
export const META_SUPERVISOR_STATE = "supervisor:state";

/** The header srv puts on a continuation (`supervisor_turn_message`). */
const SUPERVISOR_HEADER_PREFIX = "[SUPERVISOR:";

export const SUPERVISOR_MODES: readonly SupervisorMode[] = ["off", "steady", "drive"];

export const MODE_LABELS: Record<SupervisorMode, string> = { off: "Off", steady: "Steady", drive: "Drive" };

export const MODE_DESCRIPTIONS: Record<SupervisorMode, string> = {
    off: "Leave the agent to stop when it stops.",
    steady: "Keep it going when it stops only to check in. Pause for real questions.",
    drive: "Keep it going through open questions on its own best judgement. Pause for what only you can provide.",
};

type Meta = Record<string, unknown> | undefined;

/** The master switch (`supervisor:enabled`): off until the operator turns it on. */
export function supervisorEnabled(settings: Record<string, unknown> | null | undefined): boolean {
    return settings?.["supervisor:enabled"] === true;
}

/** Why Steady and Drive can't be chosen while the switch is off, said once at the top of the mode menu. */
export const SUPERVISOR_OFF_REASON = "The Supervisor is switched off in Settings, so Steady and Drive can't be chosen.";

/** The mode menu's last row: it opens the Settings pane at the Supervisor section, switch on or off. */
export const SUPERVISOR_SETTINGS_LABEL = "Supervisor settings…";

/** The pane's mode; anything unset or unknown is Off, as srv reads it. */
export function readSupervisorMode(meta: Meta): SupervisorMode {
    const v = meta?.[META_SUPERVISOR_MODE];
    return v === "steady" || v === "drive" ? v : "off";
}

/** Whether the person switched this agent's Supervisor off (an Off anyone else set holds nothing), as srv reads it. */
export function supervisorOffByPerson(meta: Meta): boolean {
    const setBy = meta?.["supervisor:setby"] as { rank?: unknown } | undefined;
    return readSupervisorMode(meta) === "off" && setBy?.rank === "person";
}

/** What srv says of the agent's initiatives for its chip, or null when it says nothing. */
export function readInitiativeSummary(meta: Meta): { active: number; slipped: boolean; stopped: boolean; paused?: string } | null {
    const v = meta?.["supervisor:aims"] as { active?: unknown; slipped?: unknown; stopped?: unknown; paused?: unknown } | null | undefined;
    if (!v || typeof v !== "object" || typeof v.active !== "number") return null;
    const paused = typeof v.paused === "string" ? { paused: v.paused } : {};
    return { active: v.active, slipped: v.slipped === true, stopped: v.stopped === true, ...paused };
}

/** The run state srv wrote, or null. */
export function readSupervisorState(meta: Meta): SupervisorState | null {
    const v = meta?.[META_SUPERVISOR_STATE];
    if (!v || typeof v !== "object" || !Array.isArray((v as SupervisorState).history)) return null;
    return v as SupervisorState;
}

/** The mode in force on the pane: its own, or, when nobody set one, the Steady that srv's state says a worker holding a
 *  Kanban task is in (`supervisor:autoworkers`). An Off the person set stays Off. */
export function supervisorModeInForce(meta: Meta): SupervisorMode {
    const own = readSupervisorMode(meta);
    if (own !== "off" || meta?.[META_SUPERVISOR_MODE] !== undefined) return own;
    const state = readSupervisorState(meta);
    return state?.auto === true && state.mode !== "off" ? state.mode : "off";
}

/** Whether the Supervisor can work on this pane: an agent of any harness (a pane with no agent provider, a terminal, has no
 *  turns to judge). Whether srv can read this harness's record is srv's answer: a refusal comes back to the chip. */
export function supervisorSupported(meta: Meta): boolean {
    const provider = meta?.["agentProvider"];
    return typeof provider === "string" && provider !== "";
}

/**
 * Why the Supervisor stopped this agent for the user, or null. Only while the
 * agent is idle: once a turn is in flight (the user answered, or anything else
 * started it), the pause is over even before srv's next decision.
 */
export function supervisorPauseReason(meta: Meta, live: boolean): string | null {
    if (live || supervisorModeInForce(meta) === "off") return null;
    const state = readSupervisorState(meta);
    if (state?.status !== "paused") return null;
    return state.reason?.trim() || "The Supervisor stopped for you.";
}

/** How srv starts a reason that says nothing judged the pane (`runner::NOT_JUDGED`). */
const NOT_JUDGED = "Not judged: ";

/** The chip's short state: "judging", "3/15", "paused", "stuck", "not judged", "auto" (a worker's own Steady) … or null. */
export function supervisorChipDetail(state: SupervisorState | null, mode: SupervisorMode, live: boolean): string | null {
    if (mode === "off" || !state || state.mode !== mode) return null;
    switch (state.status) {
        case "stuck":
            return "stuck";
        case "judging":
            return "judging";
        case "waiting":
            return "waiting";
        case "paused":
            return live ? null : "paused";
        case "done":
            return live ? null : "done";
        case "continued":
            return state.continuations > 0 ? `${state.continuations}/${state.limit}` : state.auto ? "auto" : null;
        case "watching":
            // A supervised agent that stays quiet for this reason should not leave anyone wondering: the tooltip says why.
            if (!live && state.reason?.startsWith(NOT_JUDGED)) return "not judged";
            return state.auto ? "auto" : null;
        default:
            return state.auto ? "auto" : null;
    }
}

/** A continuation's header split off a user message, or null for any other
 *  message. Only the exact shape srv writes counts. */
export function parseSupervisorHeader(
    message: string
): { body: string; mode: "steady" | "drive"; n: number; of: number } | null {
    const match = /^\[SUPERVISOR:MODE=(steady|drive) N=(\d+) OF=(\d+)\]\r?\n([\s\S]*)$/.exec(message.trim());
    if (!match) return null;
    return { mode: match[1] as "steady" | "drive", n: Number(match[2]), of: Number(match[3]), body: match[4] };
}
