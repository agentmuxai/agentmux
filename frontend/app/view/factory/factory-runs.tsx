// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// PROTOTYPE: the Factory pane's Runs section, laid out as the Drone's (drone-runs-section.tsx): filters, a list with a
// row for each piece of work going through a factory, and one run's detail with the factory's steps. Nothing answers
// for these yet, so the rows are example data put on the factories there are.

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";

import { Button, Field, Pill, SegmentedControl, Select, type PillTone } from "@/app/element/ui";
import { ArtPicture, OutcomeGlyph } from "@/app/view/art/ArtGlyph";

import { stagesOfBoard } from "../kanban/kanban-stages";
import type { KanbanBoardInfo } from "../kanban/kanban-types";
import { stageEmoji } from "./factory-emoji";
import { EXAMPLE_RUNS, type ExampleRun, type RunResult } from "./factory-example";

import "../drone/drone-runs.scss";
import "./factory-screens.scss";

type Run = ExampleRun & { board: KanbanBoardInfo };

const RESULT_WORDS: Record<RunResult, string> = {
    running: "Working",
    needs_attention: "Waiting for you",
    done: "Finished",
    failed: "Stopped",
};

const RESULT_TONES: Record<RunResult, PillTone> = { running: "accent", needs_attention: "warn", done: "ok", failed: "error" };

const BY_WORDS: Record<ExampleRun["by"], string> = { manual: "You", agent: "An agent", triggers: "A schedule" };

/** Where a run is: its step's place among the factory's steps, and that step. A finished run is at the last one. */
function placeOf(run: Run): { index: number; stages: { id: string; name: string }[] } {
    const stages = stagesOfBoard(run.board);
    const last = Math.max(0, stages.length - 1);
    return { index: run.result === "done" ? last : Math.min(run.step, last), stages };
}

function stepLabel(stage: { id: string; name: string } | undefined): string {
    return stage ? `${stageEmoji(stage.id, stage.name)} ${stage.name}` : "";
}

function ResultPill(props: { run: Run }): JSX.Element {
    return (
        <Pill tone={RESULT_TONES[props.run.result]}>
            <OutcomeGlyph result={props.run.result} animateKey={`factory-run:${props.run.id}:${props.run.result}`} />
            {RESULT_WORDS[props.run.result]}
        </Pill>
    );
}

function RunRow(props: { run: Run; selected: boolean; select: () => void }): JSX.Element {
    const place = () => placeOf(props.run);
    return (
        <Button density="compact" pressed={props.selected} class={`drone-runs-row${props.selected ? " drone-runs-row--selected" : ""}`} onClick={() => props.select()}>
            <span class="drone-runs-cell drone-runs-when">{props.run.started}</span>
            <span class="drone-runs-cell drone-runs-drone">{props.run.board.name}</span>
            <span class="drone-runs-cell">{props.run.what}</span>
            <span class="drone-runs-cell">{stepLabel(place().stages[place().index])}</span>
            <span class="drone-runs-cell">{props.run.who}</span>
            <span class="drone-runs-cell">{props.run.took}</span>
            <span class="drone-runs-cell">
                <ResultPill run={props.run} />
            </span>
        </Button>
    );
}

function RunDetail(props: { run: Run; onOpen: () => void; onClose: () => void }): JSX.Element {
    const place = () => placeOf(props.run);
    const field = (label: string, value: string) => (
        <div class="drone-runs-detail-field">
            <span class="drone-runs-detail-label">{label}</span>
            <span class="drone-runs-detail-value">{value}</span>
        </div>
    );
    /** The state of the step at `index`, seen from where the run is. */
    const stepState = (index: number): { words: string; tone: PillTone; glyph: string } => {
        if (index < place().index || props.run.result === "done") return { words: "Done", tone: "ok", glyph: "done" };
        if (index > place().index) return { words: "Not started", tone: "neutral", glyph: "waiting" };
        return { words: RESULT_WORDS[props.run.result], tone: RESULT_TONES[props.run.result], glyph: props.run.result };
    };
    return (
        <section class="drone-runs-detail" aria-label="Run">
            <div class="drone-runs-detail-head">
                <strong>
                    {props.run.what} · {RESULT_WORDS[props.run.result]}
                </strong>
                <Button density="compact" onClick={() => props.onOpen()}>
                    Open factory
                </Button>
                <Button density="compact" tone="quiet" onClick={() => props.onClose()}>
                    Close
                </Button>
            </div>
            <div class="drone-runs-detail-grid">
                {field("Factory", props.run.board.name)}
                {field("Started by", BY_WORDS[props.run.by])}
                {field("Started", props.run.started)}
                {field("Took", props.run.took)}
                {field("With", props.run.who)}
            </div>
            <div class="drone-runs-steps">
                <span class="drone-runs-detail-label">Steps</span>
                <For each={place().stages}>
                    {(stage, index) => (
                        <div class="drone-runs-step">
                            <span class="drone-runs-step-id">{stepLabel(stage)}</span>
                            <Pill tone={stepState(index()).tone}>
                                <OutcomeGlyph result={stepState(index()).glyph} animateKey={`factory-step:${props.run.id}:${stage.id}`} />
                                {stepState(index()).words}
                            </Pill>
                        </div>
                    )}
                </For>
            </div>
        </section>
    );
}

export function FactoryRuns(props: { boards: KanbanBoardInfo[]; zoom: number | string | undefined; onOpen: (slug: string) => void }): JSX.Element {
    const [factory, setFactory] = createSignal("");
    const [by, setBy] = createSignal("all");
    const [result, setResult] = createSignal("all");
    const [selected, setSelected] = createSignal<string | null>(null);
    const all = createMemo<Run[]>(() =>
        props.boards.length === 0 ? [] : EXAMPLE_RUNS.map((r) => ({ ...r, board: props.boards[r.factory % props.boards.length] }))
    );
    const runs = createMemo(() =>
        all().filter(
            (r) => (factory() === "" || r.board.slug === factory()) && (by() === "all" || r.by === by()) && (result() === "all" || r.result === result())
        )
    );
    const picked = createMemo(() => runs().find((r) => r.id === selected()) ?? null);

    return (
        <div class="drone-runs-container factory-runs">
            <div class="drone-runs" style={{ zoom: props.zoom }}>
                <p class="drone-runs-note">
                    <Pill tone="warn">Example data</Pill> These runs are made up.
                </p>
                <div class="drone-runs-filters">
                    <Field label="Factory" layout="compact">
                        <Select
                            value={factory()}
                            options={[{ value: "", label: "All factories" }, ...props.boards.map((b) => ({ value: b.slug, label: b.name }))]}
                            onChange={setFactory}
                        />
                    </Field>
                    <Field label="Started by" layout="compact">
                        <SegmentedControl
                            value={by()}
                            options={[
                                { value: "all", label: "All" },
                                { value: "manual", label: "You" },
                                { value: "agent", label: "Agents" },
                                { value: "triggers", label: "Schedules" },
                            ]}
                            onChange={setBy}
                        />
                    </Field>
                    <Field label="Result" layout="compact">
                        <Select
                            value={result()}
                            options={[{ value: "all", label: "All" }, ...Object.entries(RESULT_WORDS).map(([value, label]) => ({ value, label }))]}
                            onChange={setResult}
                        />
                    </Field>
                </div>
                <Show when={picked()} keyed>
                    {(run) => <RunDetail run={run} onOpen={() => props.onOpen(run.board.slug)} onClose={() => setSelected(null)} />}
                </Show>
                <div class="drone-runs-list-head" aria-hidden="true">
                    <span>Started</span>
                    <span>Factory</span>
                    <span>Work</span>
                    <span>Step</span>
                    <span>With</span>
                    <span>Took</span>
                    <span>Result</span>
                </div>
                <Show
                    when={runs().length > 0}
                    fallback={
                        <div class="drone-runs-empty">
                            <ArtPicture />
                            <p class="drone-runs-note">No runs yet. A run appears when work starts through a factory.</p>
                        </div>
                    }
                >
                    <For each={runs()}>{(run) => <RunRow run={run} selected={selected() === run.id} select={() => setSelected(run.id)} />}</For>
                </Show>
            </div>
        </div>
    );
}
