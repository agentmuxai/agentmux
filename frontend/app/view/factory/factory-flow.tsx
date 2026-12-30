// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A factory's flow as a chart, the same before it is made and after: its stages from top to bottom and, on the line between
// them, the points where work stops. The order is factory-graph.ts's. No counts, nothing live, nothing saved.
//
// reactive-coverage: one-shot the plan of a template is reference data, read when the template is opened.

import { createSignal, For, onMount, Show, type JSX } from "solid-js";

import { t } from "@/app/i18n/i18n";
import english from "@/app/i18n/locales/en.json";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import type { KanbanStage } from "../kanban/kanban-stages";
import { stageEmoji } from "./factory-emoji";
import { factoryFlowItems, factoryModel, factoryPlanGraph, type FactoryGate, type FactoryNode, type FactoryPlanGate } from "./factory-graph";

import "./factory-flow.scss";

/** One thing on the line: a stage, or a point where work stops until a person or a check lets it go on. */
export interface FactoryFlowStep {
    kind: "stage" | "person" | "check";
    /** Unique on the line: a stage and a gate can share one `id`. */
    key: string;
    /** The stage's or the gate's own id. */
    id: string;
    name: string;
    /** A stage's picture; a stop has none. */
    emoji?: string;
}

export interface FactoryPreview {
    steps: FactoryFlowStep[];
    /** The stage beside the line where stuck work waits for a person, when the plan has one. */
    aside: string | null;
}

/** A gate's name: the plan's own, else the app's words for a built-in one. */
export function factoryGateName(gate: FactoryGate): string {
    return gate.label || (`factory.gate.${gate.id}.label` in english ? t(`factory.gate.${gate.id}.label`) : gate.id);
}

/** The line: each stage of `chain` followed by its gates. Spec approval is counted by the app, and what it counts is the person's word. */
export function factorySteps(chain: readonly FactoryNode[], gates: readonly FactoryGate[]): FactoryFlowStep[] {
    return factoryFlowItems(chain, gates).map((item): FactoryFlowStep => {
        if (item.kind === "node") {
            const stage = chain.find((n) => n.id === item.id)?.stage;
            const name = stage?.name ?? item.id;
            return { kind: "stage", key: item.key, id: item.id, name, emoji: stageEmoji(stage?.id ?? item.id, name) };
        }
        const gate = gates.find((g) => g.id === item.id)!;
        return { kind: gate.who === "person" || gate.id === "spec-approval" ? "person" : "check", key: item.key, id: item.id, name: factoryGateName(gate) };
    });
}

/** The preview of a whole plan (`factory.template`), or null when it has no stages to draw. */
export function factoryPreview(plan: Record<string, unknown> | null | undefined): FactoryPreview | null {
    const stages = (Array.isArray(plan?.stages) ? plan.stages : []) as KanbanStage[];
    if (stages.length === 0) return null;
    const gates = (Array.isArray(plan?.gates) ? plan.gates : []) as FactoryPlanGate[];
    const model = factoryModel(factoryPlanGraph(gates), stages);
    const needs = model.nodes.find((n) => n.sources.length === 1 && n.sources[0] === "needs") ?? null;
    const chain = model.nodes.filter((n) => n !== needs);
    return { steps: factorySteps(chain, model.gates), aside: needs?.stage.name ?? null };
}

export function factoryStepWords(step: FactoryFlowStep): string {
    if (step.kind === "person") return t("factory.flow.person", { name: step.name });
    if (step.kind === "check") return t("factory.flow.check", { name: step.name });
    return step.name;
}

/** The chart itself. `draw` gives a step's content where it is more than its words (the open factory's buttons). */
export function FactoryFlowLine(props: { steps: readonly FactoryFlowStep[]; draw?: (step: FactoryFlowStep) => JSX.Element }) {
    return (
        <ol class="factory-flow__line" aria-label={t("factory.flow.label")}>
            <For each={props.steps}>
                {(step) => (
                    <li class={`factory-flow__step factory-flow__step--${step.kind}`}>
                        {props.draw ? (
                            props.draw(step)
                        ) : (
                            <>
                                <Show when={step.emoji}>
                                    <span class="factory-flow__emoji" aria-hidden="true">
                                        {step.emoji}
                                    </span>
                                </Show>
                                <span>{factoryStepWords(step)}</span>
                            </>
                        )}
                    </li>
                )}
            </For>
        </ol>
    );
}

/** The chart of the template `id`. `stages` stand in, without stops, until the whole plan is read. */
export function FactoryTemplateFlow(props: { id: string; stages: readonly { id: string; name: string }[] }) {
    const [preview, setPreview] = createSignal<FactoryPreview | null>(null);
    const [failed, setFailed] = createSignal(false);
    onMount(() => {
        void Promise.resolve()
            .then(() => RpcApi.FactoryTemplateCommand(TabRpcClient, { id: props.id }))
            .then((res) => setPreview(factoryPreview(res.template)))
            .catch(() => setFailed(true));
    });
    const steps = (): FactoryFlowStep[] => preview()?.steps ?? props.stages.map((s) => ({ kind: "stage" as const, key: `node:${s.id}`, id: s.id, name: s.name, emoji: stageEmoji(s.id, s.name) }));
    return (
        <div class="factory-flow">
            <FactoryFlowLine steps={steps()} />
            <Show when={preview()?.aside}>{(stage) => <p class="factory-flow__aside">{t("factory.flow.aside", { stage: stage() })}</p>}</Show>
            <Show when={failed()}>
                <p class="factory-flow__aside">{t("factory.flow.failed")}</p>
            </Show>
        </div>
    );
}
