// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// What the Dreams section (Memory → Dreams) shows of a dream, as plain functions of the record
// the two window-only commands return (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9).
// The tables hold the words as dictionary keys written out, so the key-usage test finds each one.

import type { PillTone } from "@/app/element/ui";
import type { DreamOpView } from "@/types/rpc/DreamOpView";
import type { DreamView } from "@/types/rpc/DreamView";

/** The most dreams one page of the list holds: what srv returns at most for one call. */
export const DREAMS_PAGE = 50;
/** How often the list is read again while a dream is queued or running. */
export const REFRESH_MS = 10_000;
/** How often the pane asks whether a second model can still check a pass, while no dream is queued or running. */
export const SECOND_MODEL_MS = 60_000;

interface Named {
    id: string;
    labelKey: string;
}

interface StateName extends Named {
    tone: PillTone;
}

/** A dream's states, as srv names them (storage/dreams.rs `state`). */
export const STATES: readonly StateName[] = [
    { id: "queued", labelKey: "memory.dreams.state.queued", tone: "neutral" },
    { id: "running", labelKey: "memory.dreams.state.running", tone: "accent" },
    { id: "checking", labelKey: "memory.dreams.state.checking", tone: "accent" },
    { id: "ready", labelKey: "memory.dreams.state.ready", tone: "accent" },
    { id: "applied", labelKey: "memory.dreams.state.applied", tone: "ok" },
    { id: "partly_applied", labelKey: "memory.dreams.state.partlyApplied", tone: "warn" },
    { id: "refused", labelKey: "memory.dreams.state.refused", tone: "warn" },
    { id: "rejected", labelKey: "memory.dreams.state.rejected", tone: "neutral" },
    { id: "reverted", labelKey: "memory.dreams.state.reverted", tone: "neutral" },
    { id: "held", labelKey: "memory.dreams.state.held", tone: "warn" },
    { id: "failed", labelKey: "memory.dreams.state.failed", tone: "error" },
];

/** What started a dream (storage/dreams.rs `trigger`). */
export const TRIGGERS: readonly Named[] = [
    { id: "compaction", labelKey: "memory.dreams.trigger.compaction" },
    { id: "idle", labelKey: "memory.dreams.trigger.idle" },
    { id: "built_up", labelKey: "memory.dreams.trigger.builtUp" },
    { id: "nightly", labelKey: "memory.dreams.trigger.nightly" },
    { id: "person", labelKey: "memory.dreams.trigger.person" },
    { id: "lessons", labelKey: "memory.dreams.trigger.lessons" },
];

/** Why a held dream waits (spec §5). A reason not listed here is shown as it was recorded. */
export const HOLD_REASONS: readonly Named[] = [
    { id: "typing", labelKey: "memory.dreams.hold.typing" },
    { id: "quota", labelKey: "memory.dreams.hold.quota" },
    { id: "busy", labelKey: "memory.dreams.hold.busy" },
    { id: "memory_changed", labelKey: "memory.dreams.hold.memoryChanged" },
    { id: "stopped", labelKey: "memory.dreams.hold.stopped" },
    { id: "skipped: stopped", labelKey: "memory.dreams.hold.stopped" },
    { id: "skipped: cap_reached", labelKey: "memory.dreams.hold.capReached" },
];

/** The wording of why a held dream waits, if the pane has one. A connected assistant's pass limit names the assistant, so
 * it is found by what it says. */
export function holdReason(reason: string): Named | undefined {
    const passes = reason.includes("memory passes for the last 24 hours");
    return passes ? { id: reason, labelKey: "memory.dreams.hold.passLimit" } : find(HOLD_REASONS, reason);
}

/** What a proposed operation does to its file (storage/dreams.rs `op`). */
export const OPS: readonly Named[] = [
    { id: "add", labelKey: "memory.dreams.op.add" },
    { id: "merge", labelKey: "memory.dreams.op.merge" },
    { id: "rewrite", labelKey: "memory.dreams.op.rewrite" },
    { id: "remove", labelKey: "memory.dreams.op.remove" },
];

export function find<T extends Named>(table: readonly T[], id: string): T | undefined {
    return table.find((row) => row.id === id);
}

/** The strings a JSON list holds (`flags`, `merged_from`); anything else the runner wrote reads as an empty list. */
export function listOf(json: string): string[] {
    try {
        const v: unknown = JSON.parse(json);
        return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && x !== "") : [];
    } catch {
        return [];
    }
}

/** How a dream's cost reads: nothing yet, tokens only (a login's plan quota), or dollars. */
type DreamCost = { kind: "none" } | { kind: "quota" } | { kind: "usd"; usd: number };

export function costOf(d: Pick<DreamView, "input_tokens" | "output_tokens" | "cost_known" | "cost_usd">): DreamCost {
    if (d.input_tokens === 0 && d.output_tokens === 0) return { kind: "none" };
    return d.cost_known ? { kind: "usd", usd: d.cost_usd } : { kind: "quota" };
}

/** Dollars to the cent, or to the tenth of a cent under a cent: a pass costs a cent or less. */
export function usdText(usd: number): string {
    return usd < 0.01 ? `$${usd.toFixed(4)}` : `$${usd.toFixed(2)}`;
}

/** The characters an operation adds to its file (negative when it shortens it). */
export function sizeChange(op: Pick<DreamOpView, "base_text" | "new_text">): number {
    return op.new_text.length - op.base_text.length;
}

/** The files a dream's operations touch, each once, in the order the operations run. */
export function filesTouched(ops: readonly Pick<DreamOpView, "filename">[]): string[] {
    return [...new Set(ops.map((o) => o.filename))];
}

/** Where the next page of the list continues: the last dream's time and id, or nothing for a page that was the last. */
export function nextCursor(page: readonly Pick<DreamView, "id" | "created_at_ms">[]): { before_ms: number; before_id: string } | undefined {
    if (page.length < DREAMS_PAGE) return undefined;
    const last = page[page.length - 1];
    return { before_ms: last.created_at_ms, before_id: last.id };
}

/** Appends a page to the list, leaving out a dream the list already holds (a page and a refresh can overlap). */
export function appendPage(list: readonly DreamView[], page: readonly DreamView[]): DreamView[] {
    const have = new Set(list.map((d) => d.id));
    return [...list, ...page.filter((d) => !have.has(d.id))];
}

/** Whether a dream is still waiting for, or in, its pass: the list is read again until none is. */
export function hasOpenDream(list: readonly Pick<DreamView, "state">[]): boolean {
    return list.some((d) => d.state === "queued" || d.state === "running" || d.state === "checking");
}

/**
 * A fresh first page laid over the list the pane holds: a dream that changed takes its new record, one that did not
 * keeps its object (its row is not drawn again), and one the list lacks is put at the top, in the page's order.
 */
export function mergeFresh(list: readonly DreamView[], page: readonly DreamView[]): DreamView[] {
    const fresh = new Map(page.map((d) => [d.id, d]));
    const have = new Set(list.map((d) => d.id));
    const merged = list.map((d) => {
        const f = fresh.get(d.id);
        return f && (f.state !== d.state || f.hold_reason !== d.hold_reason) ? f : d;
    });
    return [...page.filter((d) => !have.has(d.id)), ...merged];
}

export type Decision = "apply" | "reject" | "revert";

/**
 * What the person can decide about a dream: a ready one is applied or rejected, an applied one reverted. A ready one whose
 * apply stopped part way has changed memory, so it is finished or reverted, never rejected. It is the same for an agent's
 * memory and for Global Memory: srv applies and reverts either through the same plan (a Global dream writes entries, and
 * only a person applies one, because Global Memory is review-first).
 */
export function decisionsFor(
    d: Pick<DreamView, "state" | "memory_kind"> & Partial<Pick<DreamView, "hold_reason">>,
    ops?: readonly Pick<DreamOpView, "applied_version_id">[]
): Decision[] {
    if (d.state === "ready") {
        const stopped = d.hold_reason === "applying" || (ops ?? []).some((o) => o.applied_version_id !== "");
        return stopped ? ["apply", "revert"] : ["apply", "reject"];
    }
    // A pass that was read and has no operation changed nothing: there is nothing to revert.
    if (d.state === "applied" || d.state === "partly_applied") return ops?.length === 0 ? [] : ["revert"];
    return [];
}

/** What the checks decided about an operation (storage/dreams.rs `verdict`). Empty: no check read it (a v1 dream). */
export const CHECKS: readonly StateName[] = [
    { id: "approved", labelKey: "memory.dreams.check.approved", tone: "ok" },
    { id: "refused", labelKey: "memory.dreams.check.refused", tone: "error" },
    { id: "unchecked", labelKey: "memory.dreams.check.unchecked", tone: "neutral" },
];

/** What refused an operation. */
export const REFUSERS: readonly Named[] = [
    { id: "checker", labelKey: "memory.dreams.check.by.checker" },
    { id: "rule", labelKey: "memory.dreams.check.by.rule" },
    { id: "flag", labelKey: "memory.dreams.check.by.flag" },
];

/** One thing the checker found wrong with an operation; `checked` says its quote is a literal piece of the notes. */
interface CheckProblem {
    kind: string;
    quote: string;
    checked: boolean;
    note: string;
}

/** The problems the checker named, from the JSON srv kept; anything that is not that list reads as none. */
export function problemsOf(json: string): CheckProblem[] {
    try {
        const v: unknown = JSON.parse(json);
        if (!Array.isArray(v)) return [];
        return v
            .filter((p): p is Record<string, unknown> => typeof p === "object" && p !== null)
            .map((p) => ({
                kind: typeof p.kind === "string" ? p.kind : "",
                quote: typeof p.quote === "string" ? p.quote : "",
                checked: p.checked === true,
                note: typeof p.note === "string" ? p.note : "",
            }));
    } catch {
        return [];
    }
}

export type OpDecision = "undo" | "applyAnyway";

/**
 * What the person can do with one operation: undo it when it was applied and still stands, apply it when a check refused it
 * and it was not applied. Only a decided dream has operations to act on. A ready dream is decided as a whole, unless every
 * one of its operations was refused: its Apply has nothing to apply then, and each refusal is overridden one by one.
 */
export function opDecisionsFor(
    dreamState: string,
    o: Pick<DreamOpView, "applied_version_id" | "check" | "undone">,
    wholeApplies = true
): OpDecision[] {
    const applied = o.applied_version_id !== "" && !o.undone;
    if (applied && (dreamState === "applied" || dreamState === "partly_applied")) return ["undo"];
    const decided = dreamState === "applied" || dreamState === "partly_applied" || dreamState === "refused" || (dreamState === "ready" && !wholeApplies);
    if (o.check === "refused" && o.applied_version_id === "" && decided) return ["applyAnyway"];
    return [];
}

/**
 * How the person has Dreams applied (the `dreams:mode` setting). Empty is not chosen: dreams are applied on their own where a
 * second model can check them, and wait for the person where none can. `off` is chosen: wait for me, with no second check.
 */
export type DreamMode = "" | "off" | "review" | "autonomous";

export const MODES: readonly { id: Exclude<DreamMode, "">; labelKey: string; noteKey: string }[] = [
    { id: "off", labelKey: "memory.dreams.mode.off", noteKey: "memory.dreams.mode.offNote" },
    { id: "review", labelKey: "memory.dreams.mode.review", noteKey: "memory.dreams.mode.reviewNote" },
    { id: "autonomous", labelKey: "memory.dreams.mode.autonomous", noteKey: "memory.dreams.mode.autonomousNote" },
];

export function modeOf(value: unknown): DreamMode {
    return value === "off" || value === "review" || value === "autonomous" ? value : "";
}

/**
 * The mode a setting means, as srv reads it: a chosen mode is itself, and one not chosen follows the second model. Until
 * srv has said whether there is one (`null`), it is shown as waiting, the safe reading.
 */
export function shownMode(setting: DreamMode, secondModel: boolean | null): Exclude<DreamMode, ""> {
    if (setting !== "") return setting;
    return secondModel === true ? "autonomous" : "off";
}


/** The agents put back on review first (the `dreams:reviewfirst` setting): their ids, nothing else in the list. */
export function reviewFirstOf(value: unknown): string[] {
    if (!Array.isArray(value)) return [];
    return value.filter((v): v is string => typeof v === "string").map((v) => v.trim()).filter((v) => v !== "");
}

/** The list with `id` on it (`on`) or off it, the others unchanged and in their order. */
export function withReviewFirst(list: readonly string[], id: string, on: boolean): string[] {
    const rest = list.filter((x) => x !== id);
    return on ? [...rest, id] : rest;
}

/** The agents a dream can be asked for: not the templates (`is_seeded`), which have no memory of their own. */
export function dreamableAgents<T extends { is_seeded: number }>(defs: readonly T[]): T[] {
    return defs.filter((a) => a.is_seeded === 0);
}

/** Why srv skipped a pass: it records the reason as `skipped: <why>`. `null` for any other reason. */
export function skippedWhy(reason: string): string | null {
    return reason.startsWith("skipped: ") ? reason.slice("skipped: ".length) : null;
}

export const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

/** Whether srv noted that the rules dropped every change the pass proposed (`dream_runner::NOTHING_LEFT`). */
export function allDropped(capsHit: string): boolean {
    try {
        const notes: unknown = JSON.parse(capsHit);
        return Array.isArray(notes) && notes.includes("every proposed change was dropped");
    } catch {
        return false;
    }
}
