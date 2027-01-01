// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a factory's page shows and changes of its plan: the seat and the limit of each step, and who lets work past each
// check. Read with factory.export and saved with factory.change, as one change set the History tab can undo.

import { createEffect, createMemo, createSignal, onCleanup, untrack } from "solid-js";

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

/** What the person changed and has not saved: only those fields, so a save never writes back the others. */
export type StepEdits = Record<string, Partial<StepValue>>;
export type GateEdits = Record<string, Partial<GateValue>>;

/** `edits` of one step or check after `change`: a field set back to what the plan says is no longer a change. */
export function edited<T extends object>(edits: Partial<T> | undefined, change: Partial<T>, saved: T): Partial<T> {
    const next: Partial<T> = { ...edits, ...change };
    for (const key of Object.keys(next) as (keyof T)[]) if (same(next[key], saved[key])) delete next[key];
    return next;
}

/** The patch that applies the person's changes to the plan, or null when nothing differs. */
export function planPatch(
    plan: FactoryPlan,
    steps: StepEdits,
    gates: GateEdits
): Record<string, unknown> | null {
    const limits: Record<string, Record<string, unknown>> = {};
    for (const stage of plan.stages) {
        if (!steps[stage.id]) continue;
        const was = stepValue(stage);
        const next = { ...was, ...steps[stage.id] };
        const changed: Record<string, unknown> = {};
        if (next.seat !== was.seat) changed.seat = next.seat || null;
        if (next.wip !== was.wip) changed.wip = next.wip;
        if (Object.keys(changed).length) limits[stage.id] = changed;
    }
    let gatesChanged = false;
    const nextGates = plan.gates.map((gate) => {
        if (!gates[gate.id]) return gate;
        const was = gateValue(gate);
        const next = { ...was, ...gates[gate.id] };
        if (same(next, was)) return gate;
        gatesChanged = true;
        return gateWith(gate, next);
    });
    const patch: Record<string, unknown> = {};
    if (Object.keys(limits).length) patch.limits = limits;
    if (gatesChanged) patch.gates = nextGates;
    return Object.keys(patch).length ? patch : null;
}

/** What each factory's page has not saved, by board, so looking elsewhere and coming back loses nothing. */
const drafts = new Map<string, { steps: StepEdits; gates: GateEdits }>();

/** The plan as the factory works it now: `live` has each step's seat and limit in force, also one a plan can't carry. */
function inForce(res: { plan: Record<string, unknown>; live?: Record<string, unknown>[] }): FactoryPlan {
    const plan = res.plan as unknown as FactoryPlan;
    const live = (res.live ?? []) as unknown as PlanStage[];
    return { ...plan, stages: plan.stages.map((s) => ({ ...s, ...live.find((l) => l.id === s.id) })) };
}

/**
 * One factory's plan and the person's unsaved changes to it. `reread` is anything that changes when the factory may have
 * (its history); the plan is read again then, and what is unsaved stays.
 */
export function useFactoryPlan(slug: () => string, reread: () => unknown) {
    /** Undefined while it is read, null for a board that has no factory to change. */
    const [plan, setPlan] = createSignal<FactoryPlan | null>();
    const kept = drafts.get(untrack(slug));
    const [steps, setSteps] = createSignal<StepEdits>(kept?.steps ?? {});
    const [gates, setGates] = createSignal<GateEdits>(kept?.gates ?? {});
    createEffect(() => drafts.set(untrack(slug), { steps: steps(), gates: gates() }));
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
                if (live) setPlan(inForce(res));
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
        const board = slug();
        try {
            await RpcApi.FactoryChangeCommand(TabRpcClient, { board, patch: body });
            // The page may be gone by now: nothing of this save is still to be made.
            drafts.delete(board);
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

    const savedStep = (id: string) => stepValue(plan()?.stages.find((s) => s.id === id));
    const savedGate = (id: string) => {
        const own = plan()?.gates.find((g) => g.id === id);
        return own ? gateValue(own) : null;
    };

    return {
        plan,
        step: (id: string): StepValue => ({ ...savedStep(id), ...steps()[id] }),
        setStep: (id: string, change: Partial<StepValue>) => setSteps((all) => ({ ...all, [id]: edited(all[id], change, savedStep(id)) })),
        gate: (id: string): GateValue | null => {
            const own = savedGate(id);
            return own ? { ...own, ...gates()[id] } : null;
        },
        setGate: (id: string, change: Partial<GateValue>) => {
            const own = savedGate(id);
            if (own) setGates((all) => ({ ...all, [id]: edited(all[id], change, own) }));
        },
        dirty: () => patch() !== null,
        save,
        saving,
        error,
    };
}
export type FactoryPlanState = ReturnType<typeof useFactoryPlan>;
