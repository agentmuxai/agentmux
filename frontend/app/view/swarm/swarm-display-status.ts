// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the Swarm shows an agent doing, derived from its turn phase (moved out of swarm-view.tsx). */
import { getBlockTurnPhase } from "@/app/store/agentActivity";

// `error` is a turn that failed in this window, shown at rest as idle; `crashed` is srv's `error` for the agent.
export type AgentDisplayStatus =
    | "working"
    | "tools"
    | "stopping"
    | "idle"
    | "stopped"
    | "crashed"
    | "error"
    | "disconnected"
    | "unknown"
    | "interrupted";

/**
 * `turn_active` is turn-precise (from the health monitor on the NDJSON stream) but only meaningful
 * for persistent/ACP agent controllers. `is_agent_pane` is the discriminator, because the Rust
 * struct omits `false` fields (`skip_serializing_if = "is_false"`), so `turn_active: false` and
 * "never populated" look the same on the wire. For `is_agent_pane` panes trust `turn_active` alone:
 * `shellprocstatus` stays `"running"` for a persistent agent's whole process lifetime, idle
 * included, so OR-ing it in would show an idle agent as working. Other panes (shell/PTY, no turn
 * concept) fall back to `shellprocstatus`. See
 * docs/specs/REPORT_AGENT_PANE_STATE_RECONCILIATION_2026_07_07.md Finding 1.
 */
export function derivedRunningStatus(
    isAgentPane: boolean | undefined,
    turnActive: boolean | undefined,
    shellprocstatus: string | undefined,
): "running" | "idle" {
    if (isAgentPane) return turnActive ? "running" : "idle";
    return shellprocstatus === "running" ? "running" : "idle";
}

export function phaseToDisplayStatus(blockId: string, fallback: "running" | "idle"): AgentDisplayStatus {
    const phaseAccessor = getBlockTurnPhase(blockId);
    // A block only has a registered TurnPhase while its pane is mounted in
    // THIS renderer (registerActivity() in agentActivity.ts runs from the
    // mounted agent-pane component). A subagent running in an unmounted
    // pane, a background tab, or another workspace has no entry here — that
    // does NOT mean it's idle, it means we have no visibility into it from
    // here. Conflating the two used to render active agents as flatly
    // "idle" ("nothing in progress" when something clearly was) — see
    // docs/specs/SPEC_AMBIENT_MODEL_CALLS_FRAMEWORK_2026_07_03.md §1.4/§3.5.
    //
    // `fallback` is `node.agentStatus` — backend-verified via
    // `GetControllerStatus`/`ControllerStatus` (`derivedRunningStatus`), independent of whether this renderer has a
    // mounted pane for the block. For agent panes it's turn-precise (keyed
    // off `turn_active`, not raw process-alive `shellprocstatus` — see
    // docs/specs/REPORT_AGENT_PANE_STATE_RECONCILIATION_2026_07_07.md
    // Finding 1), so it's safe to trust here instead of falling through to
    // "unknown" for an unmounted/background agent.
    if (!phaseAccessor) return fallback === "running" ? "working" : "idle";
    const phase = phaseAccessor();
    switch (phase.kind) {
        case "Submitting":
            return "working";
        case "Streaming":
            return phase.toolsActive > 0 ? "tools" : "working";
        case "Interrupting":
            return "stopping";
        case "Done":
            if (phase.outcome === "errored") return "error";
            // A completed round can be followed by more of the same turn (a model that goes on thinking, a
            // tool continuation): while srv says the turn is still active, it is working.
            return phase.outcome === "completed" && fallback === "running" ? "working" : "idle";
        case "Disconnected":
            return "disconnected";
        default:
            // Idle: the pane has seen no stream activity it counts, but srv's turn_active is the turn-precise word.
            return fallback === "running" ? "working" : "idle";
    }
}
