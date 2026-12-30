// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a factory's page shows and changes of its plan: the seat and the limit of each step, and who lets work past each
// check. Read with factory.export and saved with factory.change, as one change set the History tab can undo.

import { createEffect, createMemo, createSignal, onCleanup } from "solid-js";

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";

export interface PlanStage {
    id: string;
    seat?: string | null;
    wip?: number | null;
}
export interface PlanGate {
    id: string;
    who?: string;
    needs?: string;
    resets_on?: string;
    by?: string[];
}
export interface FactoryPlan {
    stages: PlanStage[];
    gates: PlanGate[];
    workers: { seat: string }[];
}

export interface StepValue {
    seat: string;
    /** Null: no limit. */
    wip: number | null;
}
export type GateWho = "person" | "agent" | "computed";
export interface GateValue {
    who: GateWho;
    by: string[];
    again: boolean;
}

/** The gates the Kanban can count by itself (backend/factory/plan.rs COMPUTED_GATES). */
export const COMPUTED_GATES = ["spec-approval", "checks", "review", "merge-queue"];

export function stepValue(stage: PlanStage | undefined): StepValue {
    return { seat: stage?.seat ?? "", wip: stage?.wip ?? null };
}

/** Spec approval is counted by the app, and what it counts is the person's word: it reads as the person's. */
export function gateValue(gate: PlanGate): GateValue {
    const who = gate.id === "spec-approval" && gate.needs === "computed" ? "person" : ((gate.who || "agent") as GateWho);
    return { who, by: gate.by ?? [], again: gate.resets_on === "new_head" };
}

function gateWith(gate: PlanGate, next: GateValue): PlanGate {
    // Spec approval by the person stays counted by the app; every other choice waits on a mark.
    const counted = next.who === "computed" || (gate.id === "spec-approval" && next.who === "person");
    return {
        ...gate,
        who: counted ? "computed" : next.who,
        needs: counted ? "computed" : "marks",
        resets_on: next.again ? "new_head" : "none",
        by: next.who === "agent" ? next.by : [],
    };
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/** The patch that turns the plan into what the page shows, or null when nothing differs. */
export function planPatch(
    plan: FactoryPlan,
    steps: Record<string, StepValue>,
    gates: Record<string, GateValue>
): Record<string, unknown> | null {
    const limits: Record<string, Record<string, unknown>> = {};
    for (const stage of plan.stages) {
        const next = steps[stage.id];
        if (!next) continue;
        const was = stepValue(stage);
        const changed: Record<string, unknown> = {};
        if (next.seat !== was.seat) changed.seat = next.seat || null;
        if (next.wip !== was.wip) changed.wip = next.wip;
        if (Object.keys(changed).length) limits[stage.id] = changed;
    }
    let gatesChanged = false;
    const nextGates = plan.gates.map((gate) => {
        const next = gates[gate.id];
        if (!next || same(next, gateValue(gate))) return gate;
        gatesChanged = true;
        return gateWith(gate, next);
    });
    const patch: Record<string, unknown> = {};
    if (Object.keys(limits).length) patch.limits = limits;
    if (gatesChanged) patch.gates = nextGates;
    return Object.keys(patch).length ? patch : null;
}

/**
 * One factory's plan and the person's unsaved changes to it. `reread` is anything that changes when the factory may have
 * (its history); the plan is read again then, and what is unsaved stays.
 */
export function useFactoryPlan(slug: () => string, reread: () => unknown) {
    /** Undefined while it is read, null for a board that has no factory to change. */
    const [plan, setPlan] = createSignal<FactoryPlan | null>();
    const [steps, setSteps] = createSignal<Record<string, StepValue>>({});
    const [gates, setGates] = createSignal<Record<string, GateValue>>({});
    const [saving, setSaving] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const [saved, setSaved] = createSignal(0);

    createEffect(() => {
        const board = slug();
        reread();
        saved();
        let live = true;
        void Promise.resolve()
            .then(() => RpcApi.FactoryExportCommand(TabRpcClient, { board }))
            .then((res) => {
                if (live) setPlan(res.plan as unknown as FactoryPlan);
            })
            .catch(() => {
                if (live) setPlan(null);
            });
        onCleanup(() => {
            live = false;
        });
    });

    const patch = createMemo(() => {
        const own = plan();
        return own ? planPatch(own, steps(), gates()) : null;
    });

    const save = async () => {
        const body = patch();
        if (!body || saving()) return;
        setSaving(true);
        setError(null);
        try {
            await RpcApi.FactoryChangeCommand(TabRpcClient, { board: slug(), patch: body });
            // Shown as saved at once: the plan in hand takes the changes, then it is read again.
            const own = plan()!;
            setPlan({
                ...own,
                stages: own.stages.map((s) => (steps()[s.id] ? { ...s, ...steps()[s.id] } : s)),
                gates: (body.gates as PlanGate[] | undefined) ?? own.gates,
            });
            setSteps({});
            setGates({});
            setSaved((n) => n + 1);
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        } finally {
            setSaving(false);
        }
    };

    return {
        plan,
        step: (id: string) => steps()[id] ?? stepValue(plan()?.stages.find((s) => s.id === id)),
        setStep: (id: string, next: StepValue) => setSteps((all) => ({ ...all, [id]: next })),
        gate: (id: string) => {
            const own = plan()?.gates.find((g) => g.id === id);
            return gates()[id] ?? (own ? gateValue(own) : null);
        },
        setGate: (id: string, next: GateValue) => setGates((all) => ({ ...all, [id]: next })),
        dirty: () => patch() !== null,
        save,
        saving,
        error,
    };
}
export type FactoryPlanState = ReturnType<typeof useFactoryPlan>;
