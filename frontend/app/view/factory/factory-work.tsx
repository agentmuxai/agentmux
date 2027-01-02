// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Factory pane's Work tab, laid out as the Drone's Runs (drone-runs-section.tsx): filters, the tasks of the
// factories' boards as a list or a timeline, and one task's detail with its gates and its time in each step.

import { createEffect, createMemo, createSignal, For, Show, type JSX } from "solid-js";

import { openDestination } from "@/app/deeplinks/open";
import { Button, Field, Pill, SegmentedControl, Select, type PillTone } from "@/app/element/ui";
import { t as tr } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { ArtPicture, OutcomeGlyph } from "@/app/view/art/ArtGlyph";

import { columnOf, type ColumnId } from "../kanban/kanban-columns";
import { stageOfSource, stagesOfBoard, type KanbanStage } from "../kanban/kanban-stages";
import type { KanbanBoardInfo, KanbanTaskDetail, KanbanTaskGateMark } from "../kanban/kanban-types";
import { duration, stepColours, type StepColour } from "../kanban/task-steps";
import { TaskTime } from "../kanban/task-timeline";
import { stageEmoji } from "./factory-emoji";
import { FactoryTimeline } from "./factory-timeline";
import { FINISHED_LIMIT, RANGES, useFactoryWorkItems, type WorkItem, type WorkResult } from "./factory-work-data";

import "../drone/drone-runs.scss";
import "./factory-screens.scss";

const RESULTS: readonly WorkResult[] = ["queued", "running", "needs_attention", "done", "failed"];

const RESULT_TONES: Record<WorkResult, PillTone> = { queued: "neutral", running: "accent", needs_attention: "warn", done: "ok", failed: "error" };

function resultWords(result: WorkResult): string {
    switch (result) {
        case "queued":
            return tr("factory.work.queued");
        case "running":
            return tr("factory.work.working");
        case "needs_attention":
            return tr("kanban.time.waiting");
        case "done":
            return tr("factory.work.finished");
        case "failed":
            return tr("factory.work.stopped");
    }
}

/** The step a task is in now, as its board names it. */
function stepOf(item: WorkItem): string {
    const stage = stageOfSource(stagesOfBoard(item.board), columnOf(item.task));
    return `${stageEmoji(stage.id, stage.name)} ${stage.name}`;
}

/** Who asked for it: the person, the agent by name, or nobody at a keyboard. */
function askedBy(item: WorkItem): string {
    const { requested_by: name, filed_by: filer } = item.task.card;
    if (item.by === "manual") return tr("factory.work.you");
    if (item.by === "agent") return name || filer;
    return item.by === "automatic" ? tr("factory.work.automatic") : filer;
}

function when(item: WorkItem, now: number): string {
    if (item.startedAt !== null) return tr("factory.work.ago", { time: duration(now - item.startedAt) });
    return item.result === "queued" ? tr("factory.work.notStarted") : tr("factory.work.noTime");
}

function took(item: WorkItem, now: number): string {
    return item.startedAt === null ? "" : duration((item.endedAt ?? now) - item.startedAt);
}

function ResultPill(props: { item: WorkItem }): JSX.Element {
    return (
        <Pill tone={RESULT_TONES[props.item.result]}>
            <OutcomeGlyph result={props.item.result} animateKey={`factory-work:${props.item.task.id}:${props.item.result}`} />
            {resultWords(props.item.result)}
        </Pill>
    );
}

function WorkRow(props: { item: WorkItem; now: number; selected: boolean; select: () => void }): JSX.Element {
    return (
        <Button density="compact" pressed={props.selected} class={`drone-runs-row${props.selected ? " drone-runs-row--selected" : ""}`} onClick={() => props.select()}>
            <span class="drone-runs-cell drone-runs-when">{when(props.item, props.now)}</span>
            <span class="drone-runs-cell drone-runs-drone">{props.item.board.name}</span>
            <span class="drone-runs-cell">
                {props.item.task.title}
                <Show when={props.item.task.start_why}>{(why) => <span class="factory-work__why">{why()}</span>}</Show>
            </span>
            <span class="drone-runs-cell">{stepOf(props.item)}</span>
            <span class="drone-runs-cell">{props.item.who}</span>
            <span class="drone-runs-cell">{took(props.item, props.now)}</span>
            <span class="drone-runs-cell">
                <ResultPill item={props.item} />
            </span>
        </Button>
    );
}

function Gates(props: { marks: KanbanTaskGateMark[] }): JSX.Element {
    return (
        <Show when={props.marks.length > 0}>
            <div class="drone-runs-steps">
                <span class="drone-runs-detail-label">{tr("factory.work.gates")}</span>
                <For each={props.marks}>
                    {(mark) => (
                        <div class="drone-runs-step">
                            <span class="drone-runs-step-id">{mark.label}</span>
                            <Pill tone={mark.state === "passed" ? "ok" : "error"}>
                                <OutcomeGlyph result={mark.state === "passed" ? "done" : "failed"} animateKey={`factory-gate:${mark.task}:${mark.gate}`} />
                                {mark.state === "passed" ? tr("factory.work.passed") : tr("factory.work.failed")}
                            </Pill>
                        </div>
                    )}
                </For>
            </div>
        </Show>
    );
}

function WorkDetail(props: {
    item: WorkItem;
    now: number;
    colourOf: (stage: KanbanStage) => StepColour;
    onOpen: () => void;
    onClose: () => void;
}): JSX.Element {
    // The gates come with the task's own read; keyed on the task, so it runs once a task picked.
    const [detail, setDetail] = createSignal<KanbanTaskDetail | null>(null);
    void RpcApi.KanbanTaskCommand(TabRpcClient, { id: props.item.task.id })
        .then(setDetail)
        .catch(() => undefined);
    const field = (label: string, value: string) => (
        <Show when={value}>
            <div class="drone-runs-detail-field">
                <span class="drone-runs-detail-label">{label}</span>
                <span class="drone-runs-detail-value">{value}</span>
            </div>
        </Show>
    );
    const card = () => props.item.task.card;
    return (
        <section class="drone-runs-detail" aria-label={tr("factory.work.detail")}>
            <div class="drone-runs-detail-head">
                <strong>
                    {props.item.task.title} · {resultWords(props.item.result)}
                </strong>
                <Button density="compact" onClick={() => openDestination(`agentmux://kanban/board/${props.item.board.slug}/task/${card().num}`, { source: { kind: "person", via: "click" } })}>
                    {tr("factory.work.openTask")}
                </Button>
                <Button density="compact" onClick={() => props.onOpen()}>
                    {tr("factory.work.openFactory")}
                </Button>
                <Button density="compact" tone="quiet" onClick={() => props.onClose()}>
                    {tr("factory.work.close")}
                </Button>
            </div>
            <div class="drone-runs-detail-grid">
                {field(tr("factory.work.factory"), props.item.board.name)}
                {field(tr("factory.work.step"), stepOf(props.item))}
                {field(tr("factory.work.with"), props.item.who)}
                {field(tr("factory.work.askedBy"), askedBy(props.item))}
                {field(tr("factory.work.started"), when(props.item, props.now))}
                {field(tr("factory.work.took"), took(props.item, props.now))}
                {field(tr("factory.work.whyNot"), props.item.task.start_why ?? "")}
            </div>
            <Gates marks={detail()?.gate_marks ?? []} />
            <div class="drone-runs-steps">
                <span class="drone-runs-detail-label">{tr("kanban.time.title")}</span>
                <TaskTime steps={props.item.task.steps ?? []} stages={stagesOfBoard(props.item.board)} now={props.now} colourOf={props.colourOf} />
            </div>
        </section>
    );
}

type Choice = [() => string, (value: string) => void];

function WorkFilters(props: { boards: KanbanBoardInfo[]; factory: Choice; by: Choice; result: Choice; range: Choice; view: Choice }) {
    const rangeWords: Record<string, () => string> = {
        "24h": () => tr("factory.work.range24h"),
        "7d": () => tr("factory.work.range7d"),
        "30d": () => tr("factory.work.range30d"),
        all: () => tr("factory.work.all"),
    };
    return (
    <div class="drone-runs-filters">
        <Field label={tr("factory.work.factory")} layout="compact">
            <Select
                value={props.factory[0]()}
                options={[{ value: "", label: tr("factory.work.allFactories") }, ...props.boards.map((b) => ({ value: b.slug, label: b.name }))]}
                onChange={props.factory[1]}
            />
        </Field>
        <Field label={tr("factory.work.askedBy")} layout="compact">
            <SegmentedControl
                value={props.by[0]()}
                options={[
                    { value: "all", label: tr("factory.work.all") },
                    { value: "manual", label: tr("factory.work.you") },
                    { value: "agent", label: tr("factory.work.agents") },
                    { value: "automatic", label: tr("factory.work.automatic") },
                ]}
                onChange={props.by[1]}
            />
        </Field>
        <Field label={tr("factory.work.result")} layout="compact">
            <Select
                value={props.result[0]()}
                options={[{ value: "all", label: tr("factory.work.all") }, ...RESULTS.map((value) => ({ value, label: resultWords(value) }))]}
                onChange={props.result[1]}
            />
        </Field>
        <Field label={tr("factory.work.range")} layout="compact">
            <Select value={props.range[0]()} options={RANGES.map((r) => ({ value: r.id, label: rangeWords[r.id]() }))} onChange={props.range[1]} />
        </Field>
        <SegmentedControl
            density="compact"
            value={props.view[0]()}
            options={[
                { value: "list", label: tr("factory.work.list") },
                { value: "timeline", label: tr("factory.work.timeline") },
            ]}
            onChange={props.view[1]}
        />
    </div>
    );
}

/** The filters' own state. A factory asked for is shown, over whatever they say, and `used` is then told. */
function useWorkFilterState(props: { asked?: { slug: string } | null; onAsked?: () => void }) {
    const [factory, setFactory] = createSignal("");
    const [by, setBy] = createSignal("all");
    const [result, setResult] = createSignal("all");
    const [range, setRange] = createSignal("7d");
    createEffect(() => {
        const found = props.asked;
        if (!found) return;
        setFactory(found.slug);
        setBy("all");
        setResult("all");
        props.onAsked?.();
    });
    return { factory, setFactory, by, setBy, result, setResult, range, setRange };
}

export function FactoryWork(props: {
    boards: KanbanBoardInfo[];
    active: boolean;
    zoom: number | string | undefined;
    onOpen: (slug: string) => void;
    /** A factory to show the tasks of, over whatever the filters say. */
    asked?: { slug: string } | null;
    /** The factory asked for has been shown. */
    onAsked?: () => void;
}): JSX.Element {
    const { factory, setFactory, by, setBy, result, setResult, range, setRange } = useWorkFilterState(props);
    const [selected, setSelected] = createSignal<string | null>(null);
    const [view, setView] = createSignal("list");
    const work = useFactoryWorkItems(() => props.boards, range, () => props.active);
    const shown = createMemo(() =>
        (work.items() ?? []).filter(
            (r) => (factory() === "" || r.board.slug === factory()) && (by() === "all" || r.by === by()) && (result() === "all" || r.result === result())
        )
    );
    const picked = createMemo(() => shown().find((r) => r.task.id === selected()) ?? null);
    // Over every factory and every task read, so a step keeps its colour whatever is filtered.
    const reached = createMemo(() => {
        const names = new Set<string>();
        for (const item of work.items() ?? []) {
            const stages = stagesOfBoard(item.board);
            for (const row of item.task.steps ?? []) if (!row.ended) names.add(stageOfSource(stages, row.step as ColumnId).name);
        }
        return names;
    });
    const colours = createMemo(() => stepColours(props.boards.map(stagesOfBoard), reached()));
    const colourOf = (stage: KanbanStage) => colours().get(stage.name) ?? stage.colour;
    const rangeMs = () => RANGES.find((r) => r.id === range())?.ms ?? 0;

    return (
        <div class="drone-runs-container factory-work">
            <div class="drone-runs" style={{ zoom: props.zoom }}>
                <WorkFilters
                    boards={props.boards}
                    factory={[factory, setFactory]}
                    by={[by, setBy]}
                    result={[result, setResult]}
                    range={[range, setRange]}
                    view={[view, setView]}
                />
                <Show when={work.error()}>
                    <p class="drone-runs-note" role="alert">
                        {tr("factory.work.readFailed", { why: work.error() })}
                    </p>
                </Show>
                <Show when={work.cut().length > 0}>
                    <p class="drone-runs-note">{tr("factory.work.cut", { max: FINISHED_LIMIT, boards: work.cut().join(", ") })}</p>
                </Show>
                <Show when={picked()?.task.id} keyed>
                    {(_id) => (
                        <WorkDetail
                            item={picked()!}
                            now={work.now()}
                            colourOf={colourOf}
                            onOpen={() => props.onOpen(picked()!.board.slug)}
                            onClose={() => setSelected(null)}
                        />
                    )}
                </Show>
                <Show when={work.items() !== null} fallback={<p class="drone-runs-note">{tr("kanban.drawer.loading")}</p>}>
                    <Show
                        when={view() === "list"}
                        fallback={
                            <FactoryTimeline items={shown()} now={work.now()} rangeMs={rangeMs()} colourOf={colourOf} selected={selected()} select={setSelected} />
                        }
                    >
                        <div class="drone-runs-list-head" aria-hidden="true">
                            <span>{tr("factory.work.started")}</span>
                            <span>{tr("factory.work.factory")}</span>
                            <span>{tr("factory.work.task")}</span>
                            <span>{tr("factory.work.step")}</span>
                            <span>{tr("factory.work.with")}</span>
                            <span>{tr("factory.work.took")}</span>
                            <span>{tr("factory.work.result")}</span>
                        </div>
                        <Show
                            when={shown().length > 0}
                            fallback={
                                <div class="drone-runs-empty">
                                    <ArtPicture />
                                    <p class="drone-runs-note">{tr("factory.work.empty")}</p>
                                </div>
                            }
                        >
                            <For each={shown()}>
                                {(item) => <WorkRow item={item} now={work.now()} selected={selected() === item.task.id} select={() => setSelected(item.task.id)} />}
                            </For>
                        </Show>
                    </Show>
                </Show>
            </div>
        </div>
    );
}
