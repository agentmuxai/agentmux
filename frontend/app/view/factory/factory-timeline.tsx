// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// PROTOTYPE: the Work section as a timeline: one row a task, time across, a bar a step in that step's Kanban colour, stripes
// where it waited for a person, and a line for now. What happened and what runs, never a guess at what comes. Example data.

import { createMemo, For, Show, type JSX } from "solid-js";

import { Button, Pill } from "@/app/element/ui";
import { OutcomeGlyph } from "@/app/view/art/ArtGlyph";

import { stagesOfBoard, type KanbanStage } from "../kanban/kanban-stages";
import type { KanbanBoardInfo } from "../kanban/kanban-types";
import { stageEmoji } from "./factory-emoji";
import type { ExampleWork } from "./factory-example";

import "../kanban/kanban-stage-colours.scss";

export type TimelineItem = ExampleWork & { board: KanbanBoardInfo };

interface Segment {
    stage: KanbanStage | undefined;
    /** Minutes ago it began, and how long it lasted (to now, for the one still going). */
    from: number;
    minutes: number;
    who: string;
    waiting: boolean;
}

function segmentsOf(item: TimelineItem): Segment[] {
    const stages = stagesOfBoard(item.board);
    let from = item.startedAgo;
    return item.spans.map((s) => {
        const segment = { stage: stages[Math.min(s.step, stages.length - 1)], from, minutes: s.minutes, who: s.who, waiting: !!s.waiting };
        from -= s.minutes;
        return segment;
    });
}

export function duration(minutes: number): string {
    const hours = Math.floor(minutes / 60);
    if (hours === 0) return `${minutes}m`;
    return minutes % 60 === 0 ? `${hours}h` : `${hours}h ${minutes % 60}m`;
}

function segmentWords(s: Segment): string {
    return `${s.stage?.name ?? ""} · ${duration(s.minutes)} · ${s.waiting ? "waiting for you" : s.who}`;
}

/** The part of the track past now, so the line for now is not the track's edge. */
const PAST_NOW = 1.02;

/** A task's bar on an axis that starts `span` minutes ago and ends `end` minutes ago. */
function Track(props: { item: TimelineItem; span: number; end: number; now: boolean }): JSX.Element {
    const width = () => (props.span - props.end) * (props.now ? PAST_NOW : 1);
    const percent = (minutes: number) => (minutes / width()) * 100;
    return (
        <span class="factory-track">
            <For each={segmentsOf(props.item)}>
                {(s) => (
                    <span
                        class="factory-track__bar"
                        classList={{ "factory-track__bar--waiting": s.waiting }}
                        data-stage-colour={s.stage?.colour}
                        style={{ left: `${percent(props.span - s.from)}%`, width: `${percent(s.minutes)}%` }}
                        title={segmentWords(s)}
                    >
                        <Show when={percent(s.minutes) > 6}>
                            <span aria-hidden="true">{s.stage ? stageEmoji(s.stage.id, s.stage.name) : ""}</span>
                        </Show>
                    </span>
                )}
            </For>
            <Show when={props.now}>
                <span class="factory-track__now" style={{ left: `${percent(props.span)}%` }} />
            </Show>
        </span>
    );
}

export function FactoryTimeline(props: { items: TimelineItem[]; selected: string | null; select: (id: string) => void }): JSX.Element {
    // The axis starts at the earliest start of what is shown, on a whole hour, so a filter brings it closer.
    const span = createMemo(() => Math.max(1, Math.ceil(Math.max(0, ...props.items.map((i) => i.startedAgo)) / 60)) * 60);
    const ticks = createMemo(() => {
        const step = span() <= 120 ? 30 : span() <= 300 ? 60 : 120;
        return Array.from({ length: Math.floor(span() / step) + 1 }, (_, i) => i * step);
    });
    const used = createMemo(() => {
        const byName = new Map<string, KanbanStage>();
        for (const item of props.items) for (const s of segmentsOf(item)) if (s.stage && !s.waiting) byName.set(s.stage.name, s.stage);
        return [...byName.values()];
    });
    const titleOf = (id: string) => props.items.find((i) => i.id === id)?.what;

    return (
        <div class="factory-timeline">
            <div class="factory-timeline__key">
                <For each={used()}>
                    {(stage) => (
                        <span class="factory-timeline__mark">
                            <span class="factory-timeline__swatch" data-stage-colour={stage.colour} />
                            {stage.name}
                        </span>
                    )}
                </For>
                <span class="factory-timeline__mark">
                    <span class="factory-timeline__swatch factory-track__bar--waiting" />
                    Waiting for you
                </span>
            </div>
            <div class="factory-timeline__axis" aria-hidden="true">
                <span />
                <span class="factory-timeline__ticks">
                    <For each={ticks()}>
                        {(ago) => (
                            <span style={{ left: `${((span() - ago) / (span() * PAST_NOW)) * 100}%` }}>{ago === 0 ? "now" : `${duration(ago)} ago`}</span>
                        )}
                    </For>
                </span>
            </div>
            <For each={props.items}>
                {(item) => (
                    <Button
                        density="compact"
                        pressed={props.selected === item.id}
                        class={`factory-timeline__row${props.selected === item.id ? " factory-timeline__row--selected" : ""}`}
                        onClick={() => props.select(item.id)}
                    >
                        <span class="factory-timeline__label">
                            <span class="factory-timeline__what">
                                <OutcomeGlyph result={item.result} animateKey={`factory-time:${item.id}:${item.result}`} />
                                {item.what}
                            </span>
                            <span class="factory-timeline__sub">
                                {item.board.name}
                                <Show when={item.after && titleOf(item.after)}>{(title) => <> · after "{title()}"</>}</Show>
                            </span>
                        </span>
                        <Track item={item} span={span()} end={0} now />
                    </Button>
                )}
            </For>
        </div>
    );
}

/** One task's bar, with each part written out under it: what its details show in place of a plain list of steps. */
export function FactoryTaskTime(props: { item: TimelineItem }): JSX.Element {
    const segments = () => segmentsOf(props.item);
    const running = () => props.item.result === "running" || props.item.result === "needs_attention";
    const end = () => props.item.startedAgo - props.item.spans.reduce((sum, s) => sum + s.minutes, 0);
    return (
        <div class="factory-time">
            <span class="drone-runs-detail-label">Steps over time</span>
            <Track item={props.item} span={props.item.startedAgo} end={running() ? 0 : end()} now={running()} />
            <ul class="factory-time__parts">
                <For each={segments()}>
                    {(s) => (
                        <li>
                            <span class="factory-timeline__swatch" classList={{ "factory-track__bar--waiting": s.waiting }} data-stage-colour={s.stage?.colour} />
                            <span>{s.stage?.name}</span>
                            <span class="factory-time__muted">
                                {duration(s.minutes)}
                                {s.waiting ? "" : ` · ${s.who}`}
                            </span>
                            <Show when={s.waiting}>
                                <Pill tone="warn">Waiting for you</Pill>
                            </Show>
                        </li>
                    )}
                </For>
            </ul>
        </div>
    );
}
