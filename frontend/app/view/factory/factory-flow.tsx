// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A template's flow as a chart, before anything is made: its stages in order and the points on the line where work stops.
// It is drawn from the whole plan with the same ordering the Factory pane uses (factory-graph.ts). A preview: no counts,
// nothing live, nothing saved.
//
// reactive-coverage: one-shot the plan of a template is reference data, read when the template is opened.

import { createSignal, For, onMount, Show } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import type { KanbanStage } from "../kanban/kanban-stages";
import type { KanbanFactoryGraph } from "../kanban/kanban-types";
import { DEFAULT_FACTORY_GRAPH, factoryFlowItems, factoryModel } from "./factory-graph";

/** One thing on the line: a stage, or a point where work stops until a person or a check lets it go on. */
export interface FactoryPreviewStep {
    kind: "stage" | "person" | "check";
    key: string;
    name: string;
}

export interface FactoryPreview {
    steps: FactoryPreviewStep[];
    /** The stage beside the line where stuck work waits for a person, when the plan has one. */
    aside: string | null;
}

type PlanGate = Omit<KanbanFactoryGraph["gates"][number], "tracked">;

/** Spec approval is counted by the app, and what it counts is the person's word. */
const isPersonStop = (gate: PlanGate) => gate.who === "person" || gate.id === "spec-approval";

/** The preview of a whole plan (`factory.template`), or null when it has no stages to draw. */
export function factoryPreview(plan: Record<string, unknown> | null | undefined): FactoryPreview | null {
    const stages = (Array.isArray(plan?.stages) ? plan.stages : []) as KanbanStage[];
    if (stages.length === 0) return null;
    const gates = (Array.isArray(plan?.gates) ? plan.gates : []) as PlanGate[];
    const graph: KanbanFactoryGraph = { ...DEFAULT_FACTORY_GRAPH, gates: gates.map((g) => ({ ...g, tracked: false })) };
    const model = factoryModel(graph, null, stages);
    const needs = model.nodes.find((n) => n.sources.length === 1 && n.sources[0] === "needs") ?? null;
    const chain = model.nodes.filter((n) => n !== needs);
    const steps = factoryFlowItems(chain, model.gates).map((item): FactoryPreviewStep => {
        if (item.kind === "node") return { kind: "stage", key: item.key, name: chain.find((n) => n.id === item.id)?.stage.name ?? item.id };
        const gate = gates.find((g) => g.id === item.id);
        return { kind: gate && isPersonStop(gate) ? "person" : "check", key: item.key, name: gate?.label || item.id };
    });
    return { steps, aside: needs?.stage.name ?? null };
}

function stepWords(step: FactoryPreviewStep): string {
    if (step.kind === "person") return t("factory.flow.person", { name: step.name });
    if (step.kind === "check") return t("factory.flow.check", { name: step.name });
    return step.name;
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
    const steps = (): FactoryPreviewStep[] => preview()?.steps ?? props.stages.map((s) => ({ kind: "stage" as const, key: `node:${s.id}`, name: s.name }));
    return (
        <div class="factory-flow">
            <ol class="factory-flow__line" aria-label={t("factory.flow.label")}>
                <For each={steps()}>{(step) => <li class={`factory-flow__step factory-flow__step--${step.kind}`}>{stepWords(step)}</li>}</For>
            </ol>
            <Show when={preview()?.aside}>{(stage) => <p class="factory-flow__aside">{t("factory.flow.aside", { stage: stage() })}</p>}</Show>
            <Show when={failed()}>
                <p class="factory-flow__aside">{t("factory.flow.failed")}</p>
            </Show>
        </div>
    );
}
