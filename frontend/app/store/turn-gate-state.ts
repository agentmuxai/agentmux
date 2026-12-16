// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the windows know of the turn gate (docs/specs/SPEC_SENSITIVE_JEKT_TURN_GATE_2026_11_26.md §5, §6): the setting that says
 * whether it is `off`, `shadow` or `enforce`, and which agents are marked, from srv's `turn:gate` events. A Swarm row says so
 * under `shadow` as well as under `enforce`; the card in the agent's pane is drawn only under `enforce`.
 */

import { createSignal } from "solid-js";
import { getSettingsKeyAtom } from "@/app/store/global";

export type TurnGateMode = "off" | "shadow" | "enforce";

/** The mode a setting's value stands for: `off` and `enforce` by name, anything else (including no value) `shadow`, as srv reads it. */
export function modeOf(value: unknown): TurnGateMode {
    const v = typeof value === "string" ? value.trim().toLowerCase() : "";
    return v === "off" || v === "enforce" ? v : "shadow";
}

/** The gate's mode now. */
export function turnGateMode(): TurnGateMode {
    return modeOf(getSettingsKeyAtom("turn_gate" as never)());
}

/** Whether the gate holds the agent's own tools for a provider: only Claude Code's are covered; the others only by their MuxAPI calls. */
export function gateCoversOwnTools(provider: string | null | undefined): boolean {
    return (provider ?? "").trim().toLowerCase() === "claude";
}

const [marked, setMarked] = createSignal<ReadonlySet<string>>(new Set<string>());

/** Whether the agent in `blockId` needs the person (a message AgentMux could not prove reached it). */
export function isTurnGateMarked(blockId: string): boolean {
    return marked().has(blockId);
}

/** Record srv's word on one agent. */
export function noteTurnGateMarked(blockId: string, on: boolean): void {
    setMarked((cur) => {
        if (cur.has(blockId) === on) return cur;
        const next = new Set(cur);
        if (on) next.add(blockId);
        else next.delete(blockId);
        return next;
    });
}

/** Tests only. */
export function __resetTurnGateState(): void {
    setMarked(new Set<string>());
}
