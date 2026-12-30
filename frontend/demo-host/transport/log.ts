// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { commandOp, type CommandKind } from "./classify";

/** How the answer was made. `seed` is invented story state. `shape` is a constant the protocol needs.
 *  `copy` is an object the app itself wrote. `empty` is null, a list, or "not found". */
export type AnswerKind = "empty" | "seed" | "shape" | "copy";

export type CallRecord = {
    kind: CommandKind;
    name: string;
    op: "read" | "write";
    phase: string;
    answer: AnswerKind;
    target?: string;
    broke: boolean;
};

const ERROR_CAP = 40;

/** The spike's command log. One row per call; `report` groups them. */
export function createLog(): DemoLog {
    const calls: CallRecord[] = [];
    const errors: string[] = [];
    let phase = "boot";
    let marker = "";
    return {
        calls,
        errors,
        setPhase(next: string) {
            phase = next;
        },
        phase: () => phase,
        mark(text: string) {
            marker = text;
        },
        marker: () => marker,
        note(kind: CommandKind, name: string, answer: AnswerKind, target?: string) {
            calls.push({ kind, name, op: commandOp(kind, name), phase, answer, target, broke: false });
        },
        noteError(text: string) {
            if (errors.length < ERROR_CAP) errors.push(text.slice(0, 300));
            const recent = calls.slice(-8);
            for (const call of recent) {
                if (text.includes(call.name)) call.broke = true;
            }
        },
        report,
    };

    function report(): SpikeReport {
        const grouped = new Map<string, Group>();
        for (const call of calls) {
            const key = `${call.phase}\t${call.kind}\t${call.name}`;
            const group = grouped.get(key) ?? {
                phase: call.phase,
                kind: call.kind,
                name: call.name,
                op: call.op,
                calls: 0,
                answers: {},
                targets: {},
                broke: false,
            };
            group.calls += 1;
            group.answers[call.answer] = (group.answers[call.answer] ?? 0) + 1;
            if (call.target) group.targets[call.target] = call.answer;
            if (call.broke) group.broke = true;
            grouped.set(key, group);
        }
        const commands = [...grouped.values()];
        // Stray HTTP (an asset, a font) is not a tape command. `distinct` is the stop-rule count.
        const tape = calls.filter((call) => call.kind !== "http");
        const distinct = new Set(tape.map((call) => `${call.kind}:${call.name}`)).size;
        const http = new Set(calls.filter((call) => call.kind === "http").map((call) => call.name)).size;
        const byPhase: Record<string, number> = {};
        const phaseNames = new Map<string, Set<string>>();
        for (const call of tape) {
            const names = phaseNames.get(call.phase) ?? new Set<string>();
            names.add(`${call.kind}:${call.name}`);
            phaseNames.set(call.phase, names);
        }
        for (const [name, set] of phaseNames) byPhase[name] = set.size;
        return { phase, marker, distinct, http, byPhase, commands, errors: [...errors] };
    }
}

type Group = {
    phase: string;
    kind: CommandKind;
    name: string;
    op: "read" | "write";
    calls: number;
    answers: Partial<Record<AnswerKind, number>>;
    targets: Record<string, AnswerKind>;
    broke: boolean;
};

export type SpikeReport = {
    phase: string;
    marker: string;
    distinct: number;
    http: number;
    byPhase: Record<string, number>;
    commands: Group[];
    errors: string[];
};

export type DemoLog = {
    calls: CallRecord[];
    errors: string[];
    setPhase: (phase: string) => void;
    phase: () => string;
    mark: (text: string) => void;
    marker: () => string;
    note: (kind: CommandKind, name: string, answer: AnswerKind, target?: string) => void;
    noteError: (text: string) => void;
    report: () => SpikeReport;
};
