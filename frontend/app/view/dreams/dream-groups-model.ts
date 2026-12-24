// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What the Groups part of Memory → Dreams shows of the dream groups, as plain functions of the answer to
// `agent:memory:dream_groups` (docs/specs/SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL_2026_12_20.md §3.6).
// The answer's object is srv's own (`app_api/dream_groups_view.rs`); it is read defensively here, so a field srv
// leaves out never breaks the pane.

import type { PillTone } from "@/app/element/ui";

/** The agents one group lists before "and N more". */
export const AGENTS_SHOWN = 8;

export interface GroupRunner {
    id: string;
    /** "route", "harness" or "assistant". */
    kind: string;
    /** What the runner goes through: its route, its harness or its connection. */
    via: string;
    model: string;
    /** The runner's privacy level: "private", "trusted" or "limited". */
    level: string;
}

export interface GroupAgent {
    id: string;
    name: string;
}

export interface DreamGroupRow {
    id: string;
    name: string;
    picked: number;
    agents: GroupAgent[];
    /** The agents that dream under this group (it is the most specific match), each with the other groups that match too. */
    dreamsHere: { id: string; also: string[] }[];
    proposers: GroupRunner[];
    checkers: GroupRunner[];
}

export interface DreamGroupsAnswer {
    groups: DreamGroupRow[];
    never: string[];
    /** Why the saved list cannot be read, or null. */
    error: string | null;
}

const text = (v: unknown): string => (typeof v === "string" ? v : "");
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const obj = (v: unknown): Record<string, unknown> => (v && typeof v === "object" ? (v as Record<string, unknown>) : {});

function runnerOf(raw: unknown): GroupRunner {
    const r = obj(raw);
    return { id: text(r.id), kind: text(r.kind), via: text(r.route) || text(r.harness) || text(r.connection), model: text(r.model), level: text(r.level) };
}

function groupOf(raw: unknown): DreamGroupRow {
    const g = obj(raw);
    const preview = obj(g.preview);
    return {
        id: text(g.id),
        name: text(g.name),
        picked: typeof preview.count === "number" ? preview.count : 0,
        agents: list(preview.agents).map((a) => ({ id: text(obj(a).id), name: text(obj(a).name) })),
        dreamsHere: list(preview.dreams_here).map((d) => ({ id: text(obj(d).id), also: list(obj(d).also).map(text) })),
        proposers: list(g.proposers).map(runnerOf),
        checkers: list(g.checkers).map(runnerOf),
    };
}

/** The answer of `agent:memory:dream_groups` as the pane reads it. */
export function groupsAnswerOf(raw: unknown): DreamGroupsAnswer {
    const a = obj(raw);
    return { groups: list(a.groups).map(groupOf), never: list(a.never).map(text).filter(Boolean), error: text(a.error) || null };
}

/** The pill tone of a privacy level: where the notes go is the person's own (private), a vendor's terms (trusted) or not known (limited). */
export function levelTone(level: string): PillTone {
    if (level === "private") return "ok";
    if (level === "trusted") return "neutral";
    return "warn";
}

/** The dictionary key naming a privacy level. */
export function levelKey(level: string): string {
    if (level === "private") return "memory.dreams.groups.level.private";
    if (level === "trusted") return "memory.dreams.groups.level.trusted";
    return "memory.dreams.groups.level.limited";
}

/** A picked agent and where it dreams: here, under the group named by `elsewhere`, or, with neither, nowhere. */
export interface GroupMember extends GroupAgent {
    here: boolean;
    elsewhere: string | null;
}

/** The name a group is listed by. */
export const groupLabel = (g: DreamGroupRow): string => g.name || g.id;

const dreamsUnder = (g: DreamGroupRow, id: string): boolean => g.dreamsHere.some((d) => d.id === id);

/** The agents of a group to list, those who dream under it first, and how many are left out. An agent a group picks dreams
 *  under it, under another of `groups`, or is marked "never dream" (srv's `Place`), so one in no group's list never dreams. */
export function agentsShown(g: DreamGroupRow, groups: DreamGroupRow[] = [g]): { shown: GroupMember[]; more: number } {
    const members = g.agents.map((a) => {
        const here = dreamsUnder(g, a.id);
        const other = here ? undefined : groups.find((o) => dreamsUnder(o, a.id));
        return { ...a, here, elsewhere: other ? groupLabel(other) : null };
    });
    members.sort((a, b) => Number(b.here) - Number(a.here));
    return { shown: members.slice(0, AGENTS_SHOWN), more: Math.max(0, g.picked - AGENTS_SHOWN) };
}

/** One runner as a line: what it goes through and its model. */
export const runnerLabel = (r: GroupRunner): string => [r.via, r.model].filter(Boolean).join(" · ");
