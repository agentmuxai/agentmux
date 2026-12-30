// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Work tab as a timeline: one row a task that has started, time across, a bar a step in that step's colour, stripes
// where it waited for a person, and a line for now.

import { createMemo, For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t as tr } from "@/app/i18n/i18n";
import { OutcomeGlyph } from "@/app/view/art/ArtGlyph";

import { stagesOfBoard, type KanbanStage } from "../kanban/kanban-stages";
import { duration, segmentsOf, within, type StepColour, type TaskSegment } from "../kanban/task-steps";
import { StepSwatch, TimeTrack } from "../kanban/task-timeline";
import { stageEmoji } from "./factory-emoji";
import type { WorkItem } from "./factory-work-data";

/** The part of the track past now, so the line for now is not the track's edge. */
const PAST_NOW = 0.02;

const MIN = 60_000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;
const TICK_STEPS = [5 * MIN, 15 * MIN, 30 * MIN, HOUR, 2 * HOUR, 3 * HOUR, 6 * HOUR, 12 * HOUR, DAY, 2 * DAY, 7 * DAY, 14 * DAY, 30 * DAY];

/** At most this many gaps between the marks of the axis. */
const TICKS = 5;

interface Row {
    item: WorkItem;
    segments: TaskSegment[];
}

/** The colour of each step shown, and the stripes of waiting. */
function TimelineKey(props: { stages: KanbanStage[]; colourOf: (stage: KanbanStage) => StepColour }) {
    return (
    <div class="factory-timeline__key">
        <For each={props.stages}>
            {(stage) => (
                <span class="factory-timeline__mark">
                    <StepSwatch colour={props.colourOf(stage)} />
                    {stage.name}
                </span>
            )}
        </For>
        <span class="factory-timeline__mark">
            <StepSwatch colour="attention" waiting />
            {tr("kanban.time.waiting")}
        </span>
    </div>
    );
}

export function FactoryTimeline(props: {
    items: WorkItem[];
    now: number;
    /** How far back to draw, at most; 0 for all. */
    rangeMs: number;
    colourOf: (stage: KanbanStage) => StepColour;
    selected: string | null;
    select: (id: string) => void;
}): JSX.Element {
    const started = createMemo<Row[]>(() =>
        props.items
            .filter((item) => item.startedAt !== null)
            .map((item) => ({ item, segments: segmentsOf(item.task.steps ?? [], stagesOfBoard(item.board), props.now) }))
    );
    // The axis starts at the range's edge, or later when everything shown began later.
    const from = createMemo(() => {
        const edge = props.rangeMs > 0 ? props.now - props.rangeMs : 0;
        const earliest = Math.min(props.now - 30 * MIN, ...started().flatMap((r) => r.segments.map((s) => s.from)));
        return Math.max(edge, earliest);
    });
    const to = () => props.now + (props.now - from()) * PAST_NOW;
    const rows = createMemo(() => started().filter((r) => within(r.segments, from(), to()).length > 0));
    const ticks = createMemo(() => {
        const span = props.now - from();
        const step = TICK_STEPS.find((s) => span / s <= TICKS) ?? TICK_STEPS[TICK_STEPS.length - 1];
        return Array.from({ length: Math.floor(span / step) + 1 }, (_, i) => i * step);
    });
    const used = createMemo(() => {
        const byName = new Map<string, KanbanStage>();
        for (const row of rows()) for (const s of within(row.segments, from(), to())) if (!s.waiting) byName.set(s.stage.name, s.stage);
        return [...byName.values()];
    });
    const unstarted = () => props.items.filter((item) => item.startedAt === null && item.result === "queued").length;
    const untimed = () => props.items.length - started().length - unstarted();
    const titleOf = (id: string) => props.items.find((i) => i.task.id === id)?.task.title;

    return (
        <div class="factory-timeline">
            <TimelineKey stages={used()} colourOf={props.colourOf} />
            <Show when={rows().length > 0} fallback={<p class="drone-runs-note">{tr("factory.work.noTimeline")}</p>}>
                <div class="factory-timeline__axis" aria-hidden="true">
                    <span />
                    <span class="factory-timeline__ticks">
                        <For each={ticks()}>
                            {(ago) => (
                                <span style={{ left: `${((props.now - ago - from()) / (to() - from())) * 100}%` }}>
                                    {ago === 0 ? tr("factory.work.now") : tr("factory.work.ago", { time: duration(ago) })}
                                </span>
                            )}
                        </For>
                    </span>
                </div>
                <For each={rows()}>
                    {(row) => (
                        <Button
                            density="compact"
                            pressed={props.selected === row.item.task.id}
                            class={`factory-timeline__row${props.selected === row.item.task.id ? " factory-timeline__row--selected" : ""}`}
                            onClick={() => props.select(row.item.task.id)}
                        >
                            <span class="factory-timeline__label">
                                <span class="factory-timeline__what">
                                    <OutcomeGlyph result={row.item.result} animateKey={`factory-time:${row.item.task.id}:${row.item.result}`} />
                                    {row.item.task.title}
                                </span>
                                <span class="factory-timeline__sub">
                                    {row.item.board.name}
                                    <Show when={row.item.task.card.after?.[0]}>
                                        {(after) => <> · {tr("factory.work.after", { task: titleOf(after().id) ?? after().title })}</>}
                                    </Show>
                                </span>
                            </span>
                            <TimeTrack
                                segments={row.segments}
                                from={from()}
                                to={to()}
                                now={props.now}
                                colourOf={props.colourOf}
                                emojiOf={(stage) => stageEmoji(stage.id, stage.name)}
                            />
                        </Button>
                    )}
                </For>
            </Show>
            <Show when={unstarted() > 0}>
                <p class="drone-runs-note">{tr("factory.work.unstarted", { count: unstarted() })}</p>
            </Show>
            <Show when={untimed() > 0}>
                <p class="drone-runs-note">{tr("factory.work.untimed", { count: untimed() })}</p>
            </Show>
            <p class="drone-runs-note">{tr("kanban.time.notRecorded")}</p>
        </div>
    );
}
