// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// PROTOTYPE ONLY: made-up data for the parts of the Factory screens that nothing answers yet. Every screen that shows any of it
// says "Example data". Nothing here is saved, and this file does not go into a pull request.

import { createSignal } from "solid-js";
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

export interface Trigger {
    id: number;
    words: string;
    on: boolean;
}

export const TRIGGER_KINDS = [
    { value: "daily", label: "Every weekday at 9:00" },
    { value: "pr", label: "When a pull request is opened" },
    { value: "label", label: "When a task is labelled “ready”" },
    { value: "hook", label: "When a web address is called" },
];

export const EXAMPLE_RUNS = [
    { what: "Add a dark mode switch", where: "Review", state: "Waiting for you", when: "12 minutes ago" },
    { what: "Fix the sign-in loop", where: "Build", state: "Moss is working", when: "1 hour ago" },
    { what: "Tidy the settings page", where: "Done", state: "Finished", when: "yesterday" },
];

/** What one factory's screens hold while the window is open. */
export interface FactoryDraft {
    gates: Record<string, GateDraft>;
    steps: Record<string, StepDraft>;
    triggers: Trigger[];
    dirty: boolean;
}

const [drafts, setDrafts] = createStore<Record<string, FactoryDraft>>({});
export { drafts };

export function ensureDraft(board: string): void {
    if (!drafts[board]) setDrafts(board, { gates: {}, steps: {}, triggers: [{ id: 1, words: "Every weekday at 9:00", on: true }], dirty: false });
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

export function setTriggers(board: string, next: Trigger[]): void {
    ensureDraft(board);
    setDrafts(board, "triggers", next);
    setDrafts(board, "dirty", true);
}

export function saveDraft(board: string): void {
    if (drafts[board]) setDrafts(board, "dirty", false);
}

/** Whether the Runs tab shows, so the two layouts can be compared. */
export const [showRuns, setShowRuns] = createSignal(true);
