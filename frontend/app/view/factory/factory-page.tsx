// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One factory, laid out as the Drone lays out a drone: a bar with Run and Save, then its steps (click a step or a
// check to change it), when it runs and its history. Its work is in the pane's Work section (factory-work.tsx).

import { createMemo, createSignal, onMount, Show, type JSX } from "solid-js";

import { Button, CloseButton, Select, Switch, Tabs } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

import type { KanbanBoardInfo } from "../kanban/kanban-types";
import { FactoryBoardLink } from "./factory-board-link";
import { factoryGateName, FactoryFlowLine, factorySteps, factoryStepWords, type FactoryFlowStep } from "./factory-flow";
import type { FactoryGate, FactoryNode } from "./factory-graph";
import { FactoryLedgerList, type FactoryLedgerData } from "./factory-templates";
import { COMPUTED_GATES, useFactoryPlan, type FactoryPlanState, type GateWho } from "./factory-plan";
import { WhenToRun } from "./factory-when";

import "./factory-screens.scss";

type Tab = "steps" | "when" | "history";
type Picked = { kind: "stage" | "gate"; id: string } | null;

/** The most tasks a step can be limited to from here; a plan that already says more keeps its number. */
const MOST_AT_ONCE = 20;

function Editor(props: {
    board: KanbanBoardInfo;
    picked: NonNullable<Picked>;
    chain: FactoryNode[];
    gates: FactoryGate[];
    factory: FactoryPlanState;
    onClose: () => void;
    onBoardRefused: (why: string) => void;
}) {
    const stage = () => (props.picked.kind === "stage" ? props.chain.find((n) => n.id === props.picked.id) : undefined);
    const gate = () => (props.picked.kind === "gate" ? props.gates.find((g) => g.id === props.picked.id) : undefined);
    const title = () => {
        const g = gate();
        return stage()?.stage.name ?? (g ? factoryGateName(g) : props.picked.id);
    };
    const [agents, setAgents] = createSignal<{ value: string; label: string }[]>([]);
    onMount(() => {
        void Promise.resolve()
            .then(() => RpcApi.ListAgentDefinitionsCommand(TabRpcClient))
            .then((defs) => setAgents((defs ?? []).map((d) => ({ value: d.id, label: d.name }))))
            // No list: what the plan names is still shown.
            .catch(() => undefined);
    });

    return (
        <aside class="factory-editor" aria-label={title()}>
            <div class="factory-editor__head">
                <h3>{title()}</h3>
                <CloseButton label={t("factory.page.close")} onClick={props.onClose} />
            </div>
            <Show when={props.factory.plan() === null}>
                <p class="factory-editor__hint">{t("factory.page.noFactory")}</p>
            </Show>
            <Show when={stage()}>
                {(node) => {
                    const id = () => node().stage.id;
                    const value = () => props.factory.step(id());
                    const seats = () => {
                        const known = (props.factory.plan()?.workers ?? []).map((w) => w.seat);
                        const own = value().seat;
                        const all = own && !known.includes(own) ? [own, ...known] : known;
                        return [{ value: "", label: t("factory.page.noSeat") }, ...all.map((seat) => ({ value: seat, label: seat }))];
                    };
                    const limits = () => {
                        const own = value().wip;
                        const numbers = Array.from({ length: MOST_AT_ONCE }, (_, i) => i + 1);
                        if (own !== null && !numbers.includes(own)) numbers.push(own);
                        return [{ value: "", label: t("factory.page.noLimit") }, ...numbers.map((n) => ({ value: String(n), label: String(n) }))];
                    };
                    return (
                        <>
                            <Show when={props.factory.plan()}>
                                <label class="factory-editor__field">
                                    <span>{t("factory.page.seat")}</span>
                                    <Select value={value().seat} options={seats()} onChange={(seat) => props.factory.setStep(id(), { ...value(), seat })} />
                                </label>
                                <label class="factory-editor__field">
                                    <span>{t("factory.page.atOnce")}</span>
                                    <Select
                                        value={value().wip === null ? "" : String(value().wip)}
                                        options={limits()}
                                        onChange={(wip) => props.factory.setStep(id(), { ...value(), wip: wip === "" ? null : Number(wip) })}
                                    />
                                </label>
                            </Show>
                            <p class="factory-editor__hint">{t("factory.page.stepsOnBoard")}</p>
                            <FactoryBoardLink board={props.board} onRefused={props.onBoardRefused} />
                        </>
                    );
                }}
            </Show>
            <Show when={gate() && props.factory.gate(props.picked.id)}>
                {(_) => {
                    const id = () => props.picked.id;
                    const value = () => props.factory.gate(id())!;
                    const who = () => [
                        { value: "person", label: t("factory.page.who.person") },
                        { value: "agent", label: t("factory.page.who.agent") },
                        // Only a gate the Kanban knows how to count can be checked automatically.
                        ...(COMPUTED_GATES.includes(id()) && id() !== "spec-approval" ? [{ value: "computed", label: t("factory.page.who.computed") }] : []),
                    ];
                    // A gate several agents may mark keeps all of them until another choice is made.
                    const chosen = () => value().by.join(",");
                    const which = () => {
                        const own = chosen();
                        const extra = own && !agents().some((a) => a.value === own) ? [{ value: own, label: value().by.join(", ") }] : [];
                        return [{ value: "", label: t("factory.page.anyAgent") }, ...extra, ...agents()];
                    };
                    return (
                        <>
                            <label class="factory-editor__field">
                                <span>{t("factory.page.who")}</span>
                                <Select value={value().who} options={who()} onChange={(next) => props.factory.setGate(id(), { ...value(), who: next as GateWho })} />
                            </label>
                            <Show when={value().who === "agent"}>
                                <label class="factory-editor__field">
                                    <span>{t("factory.page.whichAgent")}</span>
                                    <Select value={chosen()} options={which()} onChange={(next) => props.factory.setGate(id(), { ...value(), by: next ? next.split(",") : [] })} />
                                </label>
                            </Show>
                            <label class="factory-editor__switch">
                                <Switch checked={value().again} onChange={(again) => props.factory.setGate(id(), { ...value(), again })} ariaLabel={t("factory.page.askAgain")} />
                                <span>{t("factory.page.askAgain")}</span>
                            </label>
                        </>
                    );
                }}
            </Show>
        </aside>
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
    const factory = useFactoryPlan(slug, () => props.ledger);
    const steps = createMemo(() => factorySteps(props.chain, props.gates));
    const tabs = [
        { id: "steps" as Tab, label: t("factory.page.steps") },
        { id: "when" as Tab, label: t("factory.page.when") },
        { id: "history" as Tab, label: t("factory.page.history") },
    ];

    const draw = (step: FactoryFlowStep) => {
        const kind = step.kind === "stage" ? ("stage" as const) : ("gate" as const);
        const sub = () => {
            const node = kind === "stage" ? props.chain.find((n) => n.id === step.id) : undefined;
            return node ? factory.step(node.stage.id).seat : "";
        };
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
                    {t("factory.page.back")}
                </Button>
                <h2 class="factory-bar__name">{props.board.name}</h2>
                <Show when={props.onRun}>
                    <Button density="compact" tone="accent" icon="play" onClick={() => props.onRun?.()}>
                        {t("factory.page.run")}
                    </Button>
                </Show>
                <Show when={factory.plan()}>
                    <Button density="compact" disabled={!factory.dirty() || factory.saving()} onClick={() => void factory.save()}>
                        {t("factory.page.save")}
                    </Button>
                </Show>
                <FactoryBoardLink board={props.board} onRefused={props.onBoardRefused} />
            </header>
            {props.runSlot}
            <Show when={factory.error()}>
                {(why) => (
                    <p class="factory-editor__hint" role="alert">
                        {why()}
                    </p>
                )}
            </Show>
            <Tabs items={tabs} value={tab()} onChange={setTab} idPrefix={`factory-${slug()}`} ariaLabel={t("factory.page.label")} />
            <Show when={tab() === "steps"}>
                <div class="factory-steps">
                    <div class="factory-graph factory-flow">
                        <FactoryFlowLine steps={steps()} draw={draw} />
                    </div>
                    <Show when={picked()} keyed>
                        {(p) => (
                            <Editor board={props.board} picked={p} chain={props.chain} gates={props.gates} factory={factory} onClose={() => setPicked(null)} onBoardRefused={props.onBoardRefused} />
                        )}
                    </Show>
                </div>
            </Show>
            <Show when={tab() === "when"}>
                <WhenToRun board={props.board} />
            </Show>
            <Show when={tab() === "history"}>
                <FactoryLedgerList data={props.ledger} onUndo={props.onUndo} undoError={props.undoError} />
            </Show>
        </div>
    );
}
