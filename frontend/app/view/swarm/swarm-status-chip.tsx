// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The status chip on a Swarm row (moved out of swarm-view.tsx, which is near the size limit). */
import { ActivityAnimation } from "@/app/element/ActivityAnimation";
import { activityBucket, type Bucket } from "@/app/element/activity-bucket";
import { AsciiSpinner } from "@/app/element/AsciiSpinner";
import { useTick } from "@/app/hook/useTick";
import { isActiveStatus, rankAgentStatus } from "@/app/store/agent-status";
import { questionCountdown } from "@/app/store/question-timer";
import { Show, createMemo, type Accessor, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import type { AgentDisplayStatus } from "./swarm-display-status";
import { longRunningToolRows, type LongRunningToolRow } from "./swarm-longrunning";

/**
 * The chip collapses the finer AgentDisplayStatus to five states:
 * **working**, the agent is mid-turn, whether generating, running tools, or
 * stopping, in red (user, 2026-09-27); **question**, mid-turn and waiting on
 * the user's answer, in the theme's primary colour; **stopped**, no process or stopped by somebody,
 * muted; **error**, srv says the agent's process ended with one, in red; and **idle**, everything else, in green. The finer-grained AgentDisplayStatus is still computed and
 * still drives other logic (e.g. which subagent rows can be retired); only
 * what the chip shows collapses.
 * docs/specs/SPEC_SWARM_QUESTION_STATE_AND_QUESTION_TIMEOUT_ACTIVITY_2026_10_02.md §3.
 */
type ChipStatus = "working" | "question" | "stopped" | "error" | "idle";

/** `awaitingUser` is `isAwaitingUser(meta, agentStatus)` from swarm-line.ts,
 *  the same check as the row's "Waiting for you" line. `browserRequest` is
 *  `awaitsBrowserAnswer(meta, agentStatus)`: the agent ended its turn with a
 *  Browser request still open, which asks the person with no turn in flight. */
export function chipStatus(status: AgentDisplayStatus, awaitingUser = false, browserRequest = false): ChipStatus {
    const ranked = rankAgentStatus({
        live: status === "working" || status === "tools" || status === "stopping",
        needsYou: awaitingUser,
        browserRequest,
        held: { stopping: status === "stopping" },
    });
    if (ranked.kind === "needs-you") return "question";
    if (isActiveStatus(ranked)) return "working";
    if (status === "crashed") return "error";
    return status === "stopped" ? "stopped" : "idle";
}

/** The word the chip shows for its state. */
function chipWord(chip: ChipStatus): string {
    if (chip === "working") return t("swarm.chip.working");
    if (chip === "question") return t("swarm.chip.question");
    // The word the app's other runtime chips use for srv's `error` (AgentRuntimeChip).
    if (chip === "error") return t("agentRuntimeChip.error");
    return chip === "stopped" ? t("swarm.chip.stopped") : t("swarm.chip.idle");
}

/** A working agent's longest-running tool call (30 s or more), as its kind of work: the chip shows it in place of the slash. */
function operationOf(rows: LongRunningToolRow[]): { bucket: Bucket; since: number } | null {
    // Rows come newest first, so the oldest is last.
    const oldest = rows.at(-1);
    return oldest ? { bucket: activityBucket({ command: oldest.command }), since: oldest.startedAt } : null;
}

function currentOperation(blockId: string | undefined): { bucket: Bucket; since: number } | null {
    return operationOf(longRunningToolRows(blockId ?? null, Date.now()));
}

// Reads `props.status`, not a destructured `status`: in Solid a destructured
// prop is read once at creation, so the chip would never follow the agent from
// working to idle.
//
// A question shows the one question timer's countdown (store/question-timer.ts),
// the same seconds as the question panel: "question 23s", or "question · paused"
// while the user is active. No timer state (the pane isn't mounted anywhere, or
// a remote row) shows plain "question".
export function AgentStatusChip(props: {
    status: AgentDisplayStatus;
    awaitingUser?: boolean;
    browserRequest?: boolean;
    /** Somebody stopped this agent (`agent:desired`), so at rest it is "stopped", not "idle". */
    stopped?: boolean;
    blockId?: string;
    /** The row's own long-running calls, already read for its header and buckets. Passed by a Swarm
     *  row so the chip does not classify the pane's whole transcript a second time each tick; a
     *  remote row has no document store here and leaves it out. */
    rows?: Accessor<LongRunningToolRow[]>;
}): JSX.Element {
    const chip = createMemo(() => chipStatus(props.status, props.awaitingUser, props.browserRequest));
    // `stopped` turns only a resting chip: a turn that runs, or a question, is still what the chip says.
    const shown = (): ChipStatus => (chip() === "idle" && props.stopped ? "stopped" : chip());
    const countdown = () => (chip() === "question" && props.blockId ? questionCountdown(props.blockId) : null);
    const tick = useTick(1000);
    const operation = createMemo(
        () => {
            if (chip() !== "working") return null;
            if (props.rows) return operationOf(props.rows());
            // No row to hand its rows down (a remote row): this pane's own transcript, once a second.
            tick();
            return currentOperation(props.blockId);
        },
        // The same call ticking again is not a new operation: the animation keeps its instance
        // instead of being rebuilt once a second on the row's new array.
        undefined,
        { equals: (a, b) => a?.bucket === b?.bucket && a?.since === b?.since }
    );
    return (
        <span class={`swarm-status-chip swarm-status-chip--${shown()}`}>
            {/* The mark and the word are one piece: a narrow row never puts one above the other. */}
            <span class="swarm-status-word">
                {/* The two animated states carry the ASCII spinner (the composer's
                    mark, one shared timer); a working agent whose current tool call has run long shows that
                    kind of work instead (ActivityAnimation); the resting states keep a still dot. */}
                <Show when={shown() === "working" || shown() === "question"} fallback={<span class="swarm-status-dot" />}>
                    <Show when={operation()} fallback={<AsciiSpinner class="swarm-status-spinner" />}>
                        {(op) => <ActivityAnimation bucket={op().bucket} since={op().since} />}
                    </Show>
                </Show>
                <span class="swarm-status-label">{chipWord(shown())}</span>
            </span>
            <Show when={countdown()}>
                {(cd) => (
                    <Show when={!cd().paused} fallback={<span class="swarm-status-countdown">{t("swarm.chip.paused")}</span>}>
                        <span class={`swarm-status-countdown swarm-status-countdown--${cd().band}`}>
                            {t("swarm.chip.seconds", { n: String(cd().seconds) })}
                        </span>
                    </Show>
                )}
            </Show>
        </span>
    );
}
