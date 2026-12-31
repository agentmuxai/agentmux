// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A task's bar over time: a part a step in that step's colour, stripes where it waited for a person. `TaskTime` is one
// task's, with each part written out under it, for a task's details; the Factory's timeline draws a `TimeTrack` a row.

import { createMemo, For, Show, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { Pill } from "@/app/element/ui";
import { t as tr } from "@/app/i18n/i18n";

import type { KanbanStage } from "./kanban-stages";
import type { KanbanTaskStep } from "./kanban-types";
import { duration, endedAt, segmentsOf, stepColours, within, type StepColour, type TaskSegment } from "./task-steps";

import "./kanban-stage-colours.scss";
import "./task-timeline.scss";

/** "Waiting for you" while it runs, "Waited for you" once it is over. */
const waitWords = (s: TaskSegment) => (s.ongoing ? tr("kanban.time.waiting") : tr("kanban.time.waited"));

/** A part in words, for its tooltip and for someone who can't see the bar. */
function segmentWords(s: TaskSegment): string {
    const who = s.waiting ? waitWords(s) : s.who;
    return [s.stage.name, duration(s.to - s.from), who].filter(Boolean).join(" · ");
}

/** The bar from `from` to `to`. `now` draws a line where it is. */
export function TimeTrack(props: {
    segments: TaskSegment[];
    from: number;
    to: number;
    now?: number;
    colourOf: (stage: KanbanStage) => StepColour;
    emojiOf?: (stage: KanbanStage) => string;
}): JSX.Element {
    const percent = (ms: number) => (ms / Math.max(1, props.to - props.from)) * 100;
    return (
        <span class="task-track">
            <For each={within(props.segments, props.from, props.to)}>
                {(s) => (
                    <span
                        class="task-track__bar"
                        classList={{ "task-track__bar--waiting": s.waiting }}
                        data-stage-colour={s.waiting ? "attention" : props.colourOf(s.stage)}
                        style={{ left: `${percent(s.from - props.from)}%`, width: `${percent(s.to - s.from)}%` }}
                        role="img"
                        {...tip(segmentWords(s), { label: true })}
                    >
                        <Show when={props.emojiOf && percent(s.to - s.from) > 6}>
                            <span aria-hidden="true">{props.emojiOf?.(s.stage)}</span>
                        </Show>
                    </span>
                )}
            </For>
            <Show when={props.now}>{(now) => <span class="task-track__now" style={{ left: `${percent(now() - props.from)}%` }} />}</Show>
        </span>
    );
}

/** A colour's square, for a legend or a written part. */
export function StepSwatch(props: { colour: StepColour; waiting?: boolean }): JSX.Element {
    return (
        <span
            class="task-swatch"
            classList={{ "task-track__bar--waiting": !!props.waiting }}
            data-stage-colour={props.waiting ? "attention" : props.colour}
            aria-hidden="true"
        />
    );
}

export function TaskTime(props: {
    steps: KanbanTaskStep[];
    stages: KanbanStage[];
    now: number;
    /** The colours of a view that shows more than this task's board. */
    colourOf?: (stage: KanbanStage) => StepColour;
}): JSX.Element {
    const end = () => endedAt(props.steps) ?? props.now;
    const segments = createMemo(() => segmentsOf(props.steps, props.stages, props.now));
    const colours = createMemo(() => stepColours([props.stages]));
    const colourOf = (stage: KanbanStage) => props.colourOf?.(stage) ?? colours().get(stage.name) ?? stage.colour;
    return (
        <Show when={segments().length > 0} fallback={<p class="task-time__note">{tr("kanban.time.none")}</p>}>
            <div class="task-time">
                <TimeTrack segments={segments()} from={segments()[0].from} to={end()} colourOf={colourOf} />
                <ul class="task-time__parts">
                    <For each={segments()}>
                        {(s) => (
                            <li>
                                <StepSwatch colour={colourOf(s.stage)} waiting={s.waiting} />
                                <span>{s.stage.name}</span>
                                <span class="task-time__muted">{[duration(s.to - s.from), s.waiting ? "" : s.who].filter(Boolean).join(" · ")}</span>
                                <Show when={s.waiting}>
                                    <Pill tone={s.ongoing ? "warn" : "neutral"}>{waitWords(s)}</Pill>
                                </Show>
                            </li>
                        )}
                    </For>
                </ul>
                <p class="task-time__note">{tr("kanban.time.notRecorded")}</p>
                <Show when={props.steps.some((s) => s.rebuilt)}>
                    <p class="task-time__note">{tr("kanban.time.rebuilt")}</p>
                </Show>
            </div>
        </Show>
    );
}
