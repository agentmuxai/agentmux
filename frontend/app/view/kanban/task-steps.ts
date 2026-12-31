// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A task's time, from the steps srv saved for it (`work_steps.rs`): parts of a bar, the colour of each step and how long
// each lasted. Pure: the Kanban's task details, the Factory's timeline and their tests share it. It draws what happened
// and what runs, never a guess at what comes.

import type { ColumnId } from "./kanban-columns";
import { STAGE_PALETTE, stageOfSource, type KanbanStage, type StageColour } from "./kanban-stages";
import type { KanbanTaskStep } from "./kanban-types";

export interface TaskSegment {
    stage: KanbanStage;
    from: number;
    to: number;
    who: string;
    /** It waited for a person. */
    waiting: boolean;
    /** It is still running: the last part of a task that hasn't ended. */
    ongoing?: boolean;
}

/** The parts of a task's bar, oldest first: each row lasts until the next, and the last until `now` unless it ended the
 *  task. Parts that touch and say the same are one. */
export function segmentsOf(steps: readonly KanbanTaskStep[], stages: readonly KanbanStage[], now: number): TaskSegment[] {
    const out: TaskSegment[] = [];
    steps.forEach((row, i) => {
        if (row.ended) return;
        const to = steps[i + 1]?.at ?? now;
        if (to <= row.at) return;
        const stage = stageOfSource(stages, row.step as ColumnId);
        const who = row.who_name || row.who;
        const last = out.at(-1);
        if (last && last.to === row.at && last.stage.id === stage.id && last.waiting === row.waiting && last.who === who) {
            last.to = to;
            last.ongoing = !steps[i + 1];
            return;
        }
        out.push({ stage, from: row.at, to, who, waiting: row.waiting, ongoing: !steps[i + 1] });
    });
    return out;
}

/** The parts that fall inside `from`..`to`, cut to it. */
export function within(segments: readonly TaskSegment[], from: number, to: number): TaskSegment[] {
    return segments.filter((s) => s.to > from && s.from < to).map((s) => ({ ...s, from: Math.max(s.from, from), to: Math.min(s.to, to) }));
}

/** When the task ended, or null while it hasn't: the first of the rows that close it, since a finished task that is
 *  released later gets a second one. */
export function endedAt(steps: readonly KanbanTaskStep[]): number | null {
    let at: number | null = null;
    for (let i = steps.length - 1; i >= 0 && steps[i].ended; i--) at = steps[i].at;
    return at;
}

/** The sources a bar shows in the step's own colour, the ones where work happens first. Waiting is striped, and Merged
 *  and Released end the bar. */
const COLOURED_SOURCES: readonly (readonly ColumnId[])[] = [
    ["research", "progress", "review"],
    ["backlog", "specd"],
];

/** Colours past the board's eight, for the steps of several boards side by side (task-timeline.scss). */
const EXTRA_COLOURS = ["extra-1", "extra-2", "extra-3", "extra-4"] as const;

/** A colour a step is drawn in: a board's, or one of the extra ones. */
export type StepColour = StageColour | (typeof EXTRA_COLOURS)[number];

/**
 * A colour for each step name among these boards, its own where no earlier name took it, so two steps of different
 * factories don't look alike. Names in `shown`, the steps some task has been in, choose first, so a stage nothing has
 * reached takes no colour from one on screen; then steps where work happens, before steps where a task only queues.
 * The colour of waiting is never handed out. With more names than colours, a later name keeps its board's colour: its
 * emoji and name still tell it apart. Give the same boards and names whatever is filtered, so a step keeps its colour.
 */
export function stepColours(boards: readonly (readonly KanbanStage[])[], shown?: ReadonlySet<string>): Map<string, StepColour> {
    // Grey last: it reads as "queued", which a step where work happens isn't.
    const hues = STAGE_PALETTE.map((p) => p.id).filter((c) => c !== "attention" && c !== "muted");
    const pool: StepColour[] = [...hues, ...EXTRA_COLOURS, "muted"];
    const taken = new Set<StepColour>();
    const colours = new Map<string, StepColour>();
    for (const onScreen of [true, false]) {
        for (const sources of COLOURED_SOURCES) {
            for (const stage of boards.flat()) {
                if ((shown?.has(stage.name) ?? true) !== onScreen) continue;
                if (colours.has(stage.name) || !stage.takes.some((s) => sources.includes(s))) continue;
                // A grey step that only queues stays grey, so it reads the same in one task's details as among factories.
                const grey = stage.colour === "muted" && sources === COLOURED_SOURCES[1];
                const own = grey || (stage.colour !== "attention" && !taken.has(stage.colour));
                const free = own ? stage.colour : pool.find((c) => !taken.has(c));
                colours.set(stage.name, free ?? stage.colour);
                taken.add(free ?? stage.colour);
            }
        }
    }
    return colours;
}

/** How long, in the two largest units that say something: "12m", "2h 5m", "3d 4h". */
export function duration(ms: number): string {
    const minutes = Math.max(0, Math.round(ms / 60_000));
    const hours = Math.floor(minutes / 60);
    const days = Math.floor(hours / 24);
    if (days > 0) return hours % 24 === 0 ? `${days}d` : `${days}d ${hours % 24}h`;
    if (hours > 0) return minutes % 60 === 0 ? `${hours}h` : `${hours}h ${minutes % 60}m`;
    return `${minutes}m`;
}
