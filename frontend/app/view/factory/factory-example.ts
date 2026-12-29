// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// PROTOTYPE ONLY: made-up data for the parts of the Factory screens that nothing answers yet. Every screen that shows any of it
// says "Example data". Nothing here is saved, and this file does not go into a pull request.

import { createStore } from "solid-js/store";

export const EXAMPLE_AGENTS = ["Pip", "Moss", "Juno", "Tansy"];

export type GateWho = "person" | "agent" | "computed";

export interface GateDraft {
    who: GateWho;
    agent: string;
    again: boolean;
}

export interface StepDraft {
    agent: string;
    atOnce: number;
}

export type WorkResult = "running" | "needs_attention" | "done" | "failed";

/** One piece of work going through a factory. `factory` and `step` are places in the lists there are. */
export interface ExampleWork {
    id: string;
    factory: number;
    what: string;
    step: number;
    /** Who has it now. */
    who: string;
    /** Everyone who held it. */
    workers: string;
    by: "manual" | "agent" | "triggers";
    /** The drone that filed it, where one did. */
    drone?: string;
    gates: { name: string; state: GateState }[];
    result: WorkResult;
    started: string;
    took: string;
    /** For the timeline: minutes ago it began, and each part in order with how long it lasted. */
    startedAgo: number;
    spans: { step: number; minutes: number; who: string; waiting?: boolean }[];
    /** The task it started after. */
    after?: string;
}

export type GateState = "passed" | "failed" | "waiting";

export const EXAMPLE_WORK: ExampleWork[] = [
    {
        id: "r1", factory: 0, what: "Add a dark mode switch", step: 3, who: "You", workers: "Pip, Moss", by: "manual",
        gates: [{ name: "Spec approval", state: "waiting" }],
        result: "needs_attention", started: "50 min ago", took: "50m", startedAgo: 50,
        spans: [{ step: 1, minutes: 14, who: "Pip" }, { step: 2, minutes: 8, who: "Moss" }, { step: 2, minutes: 28, who: "You", waiting: true }],
    },
    {
        id: "r2", factory: 0, what: "Fix the sign-in loop", step: 3, who: "Moss", workers: "Pip, Moss", by: "agent",
        gates: [{ name: "Spec approval", state: "passed" }, { name: "Checks", state: "failed" }],
        result: "running", started: "1 hr ago", took: "1h 4m", startedAgo: 64, after: "r4",
        spans: [{ step: 1, minutes: 12, who: "Pip" }, { step: 2, minutes: 9, who: "You", waiting: true }, { step: 3, minutes: 43, who: "Moss" }],
    },
    {
        id: "r3", factory: 1, what: "Write the October notes", step: 1, who: "Juno", workers: "Juno", by: "triggers", drone: "Monthly notes",
        gates: [],
        result: "running", started: "3 hr ago", took: "3h 10m", startedAgo: 190,
        spans: [{ step: 1, minutes: 190, who: "Juno" }],
    },
    {
        id: "r4", factory: 0, what: "Tidy the settings page", step: 9, who: "Pip", workers: "Pip, Juno, Tansy", by: "manual",
        gates: [{ name: "Spec approval", state: "passed" }, { name: "Checks", state: "passed" }, { name: "Review", state: "passed" }],
        result: "done", started: "7 hr ago", took: "2h 41m", startedAgo: 420,
        spans: [
            { step: 1, minutes: 22, who: "Pip" }, { step: 2, minutes: 41, who: "You", waiting: true }, { step: 3, minutes: 58, who: "Juno" },
            { step: 5, minutes: 19, who: "Tansy" }, { step: 5, minutes: 14, who: "You", waiting: true }, { step: 6, minutes: 7, who: "Tansy" },
        ],
    },
    {
        id: "r5", factory: 1, what: "Update the price table", step: 2, who: "Tansy", workers: "Tansy", by: "agent",
        gates: [{ name: "Answer approval", state: "failed" }],
        result: "failed", started: "5 hr ago", took: "18m", startedAgo: 300,
        spans: [{ step: 1, minutes: 6, who: "Tansy" }, { step: 2, minutes: 12, who: "Tansy" }],
    },
];

/** What one factory's screens hold while the window is open. */
export interface FactoryDraft {
    gates: Record<string, GateDraft>;
    steps: Record<string, StepDraft>;
    dirty: boolean;
}

const [drafts, setDrafts] = createStore<Record<string, FactoryDraft>>({});
export { drafts };

export function ensureDraft(board: string): void {
    if (!drafts[board]) setDrafts(board, { gates: {}, steps: {}, dirty: false });
}

export function gateDraft(board: string, gate: string, who: string): GateDraft {
    const own = drafts[board]?.gates[gate];
    if (own) return own;
    return { who: who === "person" || who === "computed" ? who : "agent", agent: EXAMPLE_AGENTS[1], again: true };
}

export function stepDraft(board: string, step: string, index: number): StepDraft {
    return drafts[board]?.steps[step] ?? { agent: EXAMPLE_AGENTS[index % EXAMPLE_AGENTS.length], atOnce: 3 };
}

export function setGate(board: string, gate: string, next: GateDraft): void {
    ensureDraft(board);
    setDrafts(board, "gates", gate, next);
    setDrafts(board, "dirty", true);
}

export function setStep(board: string, step: string, next: StepDraft): void {
    ensureDraft(board);
    setDrafts(board, "steps", step, next);
    setDrafts(board, "dirty", true);
}

export function saveDraft(board: string): void {
    if (drafts[board]) setDrafts(board, "dirty", false);
}
