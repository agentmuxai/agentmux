// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// PROTOTYPE: one factory, laid out as the Drone lays out a drone: a bar with Run and Save, then its steps (click a step or a
// check to change it), when it runs, its history and, to compare, a list of runs.

import { createMemo, createSignal, For, Show, type JSX } from "solid-js";

import { Button, CloseButton, NumberInput, Pill, Select, Switch, Tabs } from "@/app/element/ui";

import type { KanbanBoardInfo } from "../kanban/kanban-types";
import { FactoryBoardLink } from "./factory-board-link";
import {
    drafts,
    EXAMPLE_AGENTS,
    EXAMPLE_RUNS,
    ensureDraft,
    gateDraft,
    saveDraft,
    setGate,
    setShowRuns,
    setStep,
    setTriggers,
    showRuns,
    stepDraft,
    TRIGGER_KINDS,
    type GateWho,
} from "./factory-example";
import { factoryGateName, FactoryFlowLine, factorySteps, factoryStepWords, type FactoryFlowStep } from "./factory-flow";
import type { FactoryGate, FactoryNode } from "./factory-graph";
import { FactoryLedgerList, type FactoryLedgerData } from "./factory-templates";

import "./factory-screens.scss";

type Tab = "steps" | "when" | "history" | "runs";
type Picked = { kind: "stage" | "gate"; id: string } | null;

const ExampleMark = () => <Pill tone="warn">Example data</Pill>;

function Editor(props: {
    board: KanbanBoardInfo;
    picked: NonNullable<Picked>;
    chain: FactoryNode[];
    gates: FactoryGate[];
    onClose: () => void;
    onBoardRefused: (why: string) => void;
}) {
    const slug = () => props.board.slug;
    const stageIndex = () => props.chain.findIndex((n) => n.id === props.picked.id);
    const stage = () => (props.picked.kind === "stage" ? props.chain[stageIndex()] : undefined);
    const gate = () => (props.picked.kind === "gate" ? props.gates.find((g) => g.id === props.picked.id) : undefined);
    const agents = EXAMPLE_AGENTS.map((a) => ({ value: a, label: a }));
    const title = () => {
        const g = gate();
        return stage()?.stage.name ?? (g ? factoryGateName(g) : props.picked.id);
    };

    return (
        <aside class="factory-editor" aria-label={title()}>
            <div class="factory-editor__head">
                <h3>{title()}</h3>
                <CloseButton label="Close" onClick={props.onClose} />
            </div>
            <ExampleMark />
            <Show when={stage()}>
                {(node) => {
                    const draft = () => stepDraft(slug(), node().id, stageIndex());
                    return (
                        <>
                            <label class="factory-editor__field">
                                <span>Who works on this step</span>
                                <Select value={draft().agent} options={agents} onChange={(agent) => setStep(slug(), node().id, { ...draft(), agent })} />
                            </label>
                            <label class="factory-editor__field">
                                <span>Most tasks at once</span>
                                <NumberInput value={draft().atOnce} min={1} max={20} step={1} onChange={(atOnce) => setStep(slug(), node().id, { ...draft(), atOnce })} />
                            </label>
                            <p class="factory-editor__hint">Steps are named and ordered on the factory's board.</p>
                            <FactoryBoardLink board={props.board} onRefused={props.onBoardRefused} />
                        </>
                    );
                }}
            </Show>
            <Show when={gate()}>
                {(g) => {
                    // Spec approval is counted by the app, and what it counts is the person's word (factory-flow.tsx).
                    const draft = () => gateDraft(slug(), g().id, g().id === "spec-approval" ? "person" : g().who);
                    return (
                        <>
                            <label class="factory-editor__field">
                                <span>Who lets work past this point</span>
                                <Select
                                    value={draft().who}
                                    options={[
                                        { value: "person", label: "You" },
                                        { value: "agent", label: "An agent" },
                                        { value: "computed", label: "Checked automatically" },
                                    ]}
                                    onChange={(who) => setGate(slug(), g().id, { ...draft(), who: who as GateWho })}
                                />
                            </label>
                            <Show when={draft().who === "agent"}>
                                <label class="factory-editor__field">
                                    <span>Which agent</span>
                                    <Select value={draft().agent} options={agents} onChange={(agent) => setGate(slug(), g().id, { ...draft(), agent })} />
                                </label>
                            </Show>
                            <label class="factory-editor__switch">
                                <Switch checked={draft().again} onChange={(again) => setGate(slug(), g().id, { ...draft(), again })} ariaLabel="Ask again when the work changes" />
                                <span>Ask again when the work changes</span>
                            </label>
                        </>
                    );
                }}
            </Show>
        </aside>
    );
}

function WhenToRun(props: { board: string }) {
    ensureDraft(props.board);
    const [kind, setKind] = createSignal(TRIGGER_KINDS[1].value);
    const list = () => drafts[props.board]?.triggers ?? [];
    const add = () => {
        const words = TRIGGER_KINDS.find((k) => k.value === kind())?.label ?? kind();
        setTriggers(props.board, [...list(), { id: Date.now(), words, on: true }]);
    };
    return (
        <section class="factory-when" aria-label="When to run">
            <ExampleMark />
            <p class="factory-editor__hint">Work also starts whenever you press Run, or a task is added to the factory's board.</p>
            <ul class="factory-rows">
                <For each={list()}>
                    {(trigger) => (
                        <li class="factory-rows__row">
                            <Switch
                                checked={trigger.on}
                                onChange={(on) => setTriggers(props.board, list().map((x) => (x.id === trigger.id ? { ...x, on } : x)))}
                                ariaLabel={trigger.words}
                            />
                            <span class="factory-rows__main">{trigger.words}</span>
                            <Button density="compact" tone="quiet" onClick={() => setTriggers(props.board, list().filter((x) => x.id !== trigger.id))}>
                                Remove
                            </Button>
                        </li>
                    )}
                </For>
            </ul>
            <div class="factory-when__add">
                <Select value={kind()} options={TRIGGER_KINDS} onChange={setKind} ariaLabel="What starts it" />
                <Button density="compact" icon="plus" onClick={add}>
                    Add
                </Button>
            </div>
        </section>
    );
}

function Runs() {
    return (
        <section aria-label="Runs">
            <ExampleMark />
            <ul class="factory-rows">
                <For each={EXAMPLE_RUNS}>
                    {(run) => (
                        <li class="factory-rows__row">
                            <span class="factory-rows__main">{run.what}</span>
                            <span>{run.where}</span>
                            <span>{run.state}</span>
                            <span class="factory-rows__muted">{run.when}</span>
                        </li>
                    )}
                </For>
            </ul>
        </section>
    );
}

export function FactoryPage(props: {
    board: KanbanBoardInfo;
    chain: FactoryNode[];
    gates: FactoryGate[];
    ledger: FactoryLedgerData | null;
    undoError: string | null;
    onUndo: (changeId: string) => Promise<void>;
    onRun?: () => void;
    onBack: () => void;
    onBoardRefused: (why: string) => void;
    /** The "Run" question, shown under the bar. */
    runSlot: JSX.Element;
}) {
    const [tab, setTab] = createSignal<Tab>("steps");
    const [picked, setPicked] = createSignal<Picked>(null);
    const slug = () => props.board.slug;
    const steps = createMemo(() => factorySteps(props.chain, props.gates));
    const tabs = createMemo(() => [
        { id: "steps" as Tab, label: "Steps" },
        { id: "when" as Tab, label: "When to run" },
        { id: "history" as Tab, label: "History" },
        ...(showRuns() ? [{ id: "runs" as Tab, label: "Runs" }] : []),
    ]);
    const shownTab = () => (tab() === "runs" && !showRuns() ? "steps" : tab());

    const draw = (step: FactoryFlowStep) => {
        const kind = step.kind === "stage" ? ("stage" as const) : ("gate" as const);
        const sub = () =>
            kind === "stage"
                ? stepDraft(
                      slug(),
                      step.id,
                      props.chain.findIndex((n) => n.id === step.id)
                  ).agent
                : "";
        return (
            <Button
                density="compact"
                tone="quiet"
                class="factory-step"
                pressed={picked()?.kind === kind && picked()?.id === step.id}
                onClick={() => setPicked({ kind, id: step.id })}
            >
                <Show when={step.emoji}>
                    <span class="factory-flow__emoji" aria-hidden="true">
                        {step.emoji}
                    </span>
                </Show>
                <span>{factoryStepWords(step)}</span>
                <Show when={sub()}>
                    <span class="factory-step__who">{sub()}</span>
                </Show>
            </Button>
        );
    };

    return (
        <div class="factory-page">
            <header class="factory-bar">
                <Button density="compact" tone="quiet" icon="arrow-left" onClick={() => props.onBack()}>
                    All factories
                </Button>
                <h2 class="factory-bar__name">{props.board.name}</h2>
                <Show when={props.onRun}>
                    <Button density="compact" tone="accent" icon="play" onClick={() => props.onRun?.()}>
                        Run
                    </Button>
                </Show>
                <Button density="compact" disabled={!drafts[slug()]?.dirty} onClick={() => saveDraft(slug())}>
                    Save
                </Button>
                <FactoryBoardLink board={props.board} onRefused={props.onBoardRefused} />
            </header>
            {props.runSlot}
            <div class="factory-tabs">
                <Tabs items={tabs()} value={shownTab()} onChange={setTab} idPrefix={`factory-${slug()}`} ariaLabel="Factory" />
                <label class="factory-tabs__compare">
                    <Switch checked={showRuns()} onChange={setShowRuns} ariaLabel="Show the Runs tab" />
                    <span>Show the Runs tab (to compare)</span>
                </label>
            </div>
            <Show when={shownTab() === "steps"}>
                <p class="factory-editor__hint">
                    <ExampleMark /> The agent names beside the steps are made up.
                </p>
                <div class="factory-steps">
                    <div class="factory-graph factory-flow">
                        <FactoryFlowLine steps={steps()} draw={draw} />
                    </div>
                    <Show when={picked()} keyed>
                        {(p) => (
                            <Editor board={props.board} picked={p} chain={props.chain} gates={props.gates} onClose={() => setPicked(null)} onBoardRefused={props.onBoardRefused} />
                        )}
                    </Show>
                </div>
            </Show>
            <Show when={shownTab() === "when"}>
                <WhenToRun board={slug()} />
            </Show>
            <Show when={shownTab() === "history"}>
                <FactoryLedgerList data={props.ledger} onUndo={props.onUndo} undoError={props.undoError} />
            </Show>
            <Show when={shownTab() === "runs"}>
                <Runs />
            </Show>
        </div>
    );
}
