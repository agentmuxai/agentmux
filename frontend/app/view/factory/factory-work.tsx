// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// PROTOTYPE: the Factory pane's Work section, laid out as the Drone's Runs (drone-runs-section.tsx): filters, a list with
// a row for each piece of work going through a factory, and one item's detail with its steps and gates. Nothing answers
// for these yet, so the rows are example data put on the factories there are.

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";

import { Button, Field, Pill, SegmentedControl, Select, type PillTone } from "@/app/element/ui";
import { ArtPicture, OutcomeGlyph } from "@/app/view/art/ArtGlyph";

import { stagesOfBoard } from "../kanban/kanban-stages";
import type { KanbanBoardInfo } from "../kanban/kanban-types";
import { stageEmoji } from "./factory-emoji";
import { EXAMPLE_WORK, type ExampleWork, type GateState, type WorkResult } from "./factory-example";

import "../drone/drone-runs.scss";
import "./factory-screens.scss";

type Item = ExampleWork & { board: KanbanBoardInfo };

const RESULT_WORDS: Record<WorkResult, string> = {
    running: "Working",
    needs_attention: "Waiting for you",
    done: "Finished",
    failed: "Stopped",
};

const RESULT_TONES: Record<WorkResult, PillTone> = { running: "accent", needs_attention: "warn", done: "ok", failed: "error" };

const BY_WORDS: Record<ExampleWork["by"], string> = { manual: "You", agent: "An agent", triggers: "A drone" };

const GATE_PILLS: Record<GateState, { words: string; tone: PillTone; glyph: string }> = {
    passed: { words: "Passed", tone: "ok", glyph: "done" },
    failed: { words: "Failed", tone: "error", glyph: "failed" },
    waiting: { words: "Waiting", tone: "warn", glyph: "waiting" },
};

/** Where a piece of work is: its step's place among the factory's steps, and that step. Finished work is at the last one. */
function placeOf(item: Item): { index: number; stages: { id: string; name: string }[] } {
    const stages = stagesOfBoard(item.board);
    const last = Math.max(0, stages.length - 1);
    return { index: item.result === "done" ? last : Math.min(item.step, last), stages };
}

function stepLabel(stage: { id: string; name: string } | undefined): string {
    return stage ? `${stageEmoji(stage.id, stage.name)} ${stage.name}` : "";
}

function ResultPill(props: { item: Item }): JSX.Element {
    return (
        <Pill tone={RESULT_TONES[props.item.result]}>
            <OutcomeGlyph result={props.item.result} animateKey={`factory-work:${props.item.id}:${props.item.result}`} />
            {RESULT_WORDS[props.item.result]}
        </Pill>
    );
}

function WorkRow(props: { item: Item; selected: boolean; select: () => void }): JSX.Element {
    const place = () => placeOf(props.item);
    return (
        <Button density="compact" pressed={props.selected} class={`drone-runs-row${props.selected ? " drone-runs-row--selected" : ""}`} onClick={() => props.select()}>
            <span class="drone-runs-cell drone-runs-when">{props.item.started}</span>
            <span class="drone-runs-cell drone-runs-drone">{props.item.board.name}</span>
            <span class="drone-runs-cell">{props.item.what}</span>
            <span class="drone-runs-cell">{stepLabel(place().stages[place().index])}</span>
            <span class="drone-runs-cell">{props.item.who}</span>
            <span class="drone-runs-cell">{props.item.took}</span>
            <span class="drone-runs-cell">
                <ResultPill item={props.item} />
            </span>
        </Button>
    );
}

function WorkDetail(props: { item: Item; onOpen: () => void; onClose: () => void }): JSX.Element {
    const place = () => placeOf(props.item);
    const field = (label: string, value: string) => (
        <div class="drone-runs-detail-field">
            <span class="drone-runs-detail-label">{label}</span>
            <span class="drone-runs-detail-value">{value}</span>
        </div>
    );
    /** The state of the step at `index`, seen from where the work is. */
    const stepState = (index: number): { words: string; tone: PillTone; glyph: string } => {
        if (index < place().index || props.item.result === "done") return { words: "Done", tone: "ok", glyph: "done" };
        if (index > place().index) return { words: "Not started", tone: "neutral", glyph: "waiting" };
        return { words: RESULT_WORDS[props.item.result], tone: RESULT_TONES[props.item.result], glyph: props.item.result };
    };
    return (
        <section class="drone-runs-detail" aria-label="Work">
            <div class="drone-runs-detail-head">
                <strong>
                    {props.item.what} · {RESULT_WORDS[props.item.result]}
                </strong>
                <Button density="compact" onClick={() => props.onOpen()}>
                    Open factory
                </Button>
                <Button density="compact" tone="quiet" onClick={() => props.onClose()}>
                    Close
                </Button>
            </div>
            <div class="drone-runs-detail-grid">
                {field("Factory", props.item.board.name)}
                {field("Started by", props.item.drone ? `The drone "${props.item.drone}"` : BY_WORDS[props.item.by])}
                {field("Started", props.item.started)}
                {field("Took", props.item.took)}
                {field("Worked by", props.item.workers)}
            </div>
            <Show when={props.item.gates.length > 0}>
                <div class="drone-runs-steps">
                    <span class="drone-runs-detail-label">Gates</span>
                    <For each={props.item.gates}>
                        {(gate) => (
                            <div class="drone-runs-step">
                                <span class="drone-runs-step-id">{gate.name}</span>
                                <Pill tone={GATE_PILLS[gate.state].tone}>
                                    <OutcomeGlyph result={GATE_PILLS[gate.state].glyph} animateKey={`factory-gate:${props.item.id}:${gate.name}`} />
                                    {GATE_PILLS[gate.state].words}
                                </Pill>
                            </div>
                        )}
                    </For>
                </div>
            </Show>
            <div class="drone-runs-steps">
                <span class="drone-runs-detail-label">Steps</span>
                <For each={place().stages}>
                    {(stage, index) => (
                        <div class="drone-runs-step">
                            <span class="drone-runs-step-id">{stepLabel(stage)}</span>
                            <Pill tone={stepState(index()).tone}>
                                <OutcomeGlyph result={stepState(index()).glyph} animateKey={`factory-step:${props.item.id}:${stage.id}`} />
                                {stepState(index()).words}
                            </Pill>
                        </div>
                    )}
                </For>
            </div>
        </section>
    );
}

export function FactoryWork(props: { boards: KanbanBoardInfo[]; zoom: number | string | undefined; onOpen: (slug: string) => void }): JSX.Element {
    const [factory, setFactory] = createSignal("");
    const [by, setBy] = createSignal("all");
    const [result, setResult] = createSignal("all");
    const [selected, setSelected] = createSignal<string | null>(null);
    const all = createMemo<Item[]>(() =>
        props.boards.length === 0 ? [] : EXAMPLE_WORK.map((r) => ({ ...r, board: props.boards[r.factory % props.boards.length] }))
    );
    const shown = createMemo(() =>
        all().filter(
            (r) => (factory() === "" || r.board.slug === factory()) && (by() === "all" || r.by === by()) && (result() === "all" || r.result === result())
        )
    );
    const picked = createMemo(() => shown().find((r) => r.id === selected()) ?? null);

    return (
        <div class="drone-runs-container factory-work">
            <div class="drone-runs" style={{ zoom: props.zoom }}>
                <p class="drone-runs-note">
                    <Pill tone="warn">Example data</Pill> This work is made up.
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
                                { value: "triggers", label: "Drones" },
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
                    {(item) => <WorkDetail item={item} onOpen={() => props.onOpen(item.board.slug)} onClose={() => setSelected(null)} />}
                </Show>
                <div class="drone-runs-list-head" aria-hidden="true">
                    <span>Started</span>
                    <span>Factory</span>
                    <span>Task</span>
                    <span>Step</span>
                    <span>With</span>
                    <span>Took</span>
                    <span>Result</span>
                </div>
                <Show
                    when={shown().length > 0}
                    fallback={
                        <div class="drone-runs-empty">
                            <ArtPicture />
                            <p class="drone-runs-note">No work yet. It appears here when a task starts through a factory.</p>
                        </div>
                    }
                >
                    <For each={shown()}>{(item) => <WorkRow item={item} selected={selected() === item.id} select={() => setSelected(item.id)} />}</For>
                </Show>
            </div>
        </div>
    );
}
