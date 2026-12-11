// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A series of Browser calls as one line. A sign-in or a settings change is fifteen to thirty Browser
 * calls (open, snapshot, find, click, fill, wait, ...); two or more in a row, on one pane, with
 * nothing else between, fold into one `hidden_run` row that carries a `series`: the line names the
 * site, the step count and the latest call with its state, and the hover lists every step. A view-layer
 * derivation like `deriveDisplayNodes` (verbosity.ts): the stored rows, history, search and copy stay
 * complete, and the run opens in place the way a run of hidden rows does (same pin, same id scheme).
 *
 * One call alone stays an ordinary row. A thinking block between two calls does not end the series (the
 * model thinks between most calls): it folds in with them. Any other row, or a call on another pane,
 * ends it.
 */

import { t } from "@/app/i18n/i18n";
import { toolDetailOf, toolNameOf } from "../../../agent-model/tool-descriptors";
import type { DocumentNode, HiddenRunNode, ToolNode, ToolSeries, ToolSeriesStep } from "../../../agent-model/types";
import { hiddenRunId } from "./verbosity";

/** What a Browser answer starts with when nothing has happened yet because the person must act (crates/mcp browser_waiting). */
const WAITING_PREFIX = "Waiting for the person";

export const isBrowserCall = (node: DocumentNode): node is ToolNode & { type: "tool" } =>
    node.type === "tool" && /^(?:mcp__agentmux__)?Browser$/.test(toolNameOf(node));

/** A thinking block (not a cancelled one), which a series folds in when calls follow it. */
const isThinking = (node: DocumentNode): boolean =>
    node.type === "markdown" && !!node.metadata?.thinking && !node.metadata?.canceled;

const param = (node: ToolNode, key: string): string | undefined => {
    const v = (node.params as Record<string, unknown> | undefined)?.[key];
    return typeof v === "string" && v ? v : undefined;
};

/** The text of a tool result, whatever shape the provider gave it; "" when there is none (or it is unloaded). */
function resultText(result: unknown): string {
    if (typeof result === "string") return result;
    if (result == null || typeof result !== "object") return "";
    const content = (result as { content?: unknown; text?: unknown }).content ?? (result as { text?: unknown }).text;
    if (typeof content === "string") return content;
    if (Array.isArray(content)) {
        return content.map((c) => (typeof c === "string" ? c : typeof c?.text === "string" ? c.text : "")).join("");
    }
    return "";
}

/** The provider gated the call: the person owes a decision, and the decision panel is on its row. */
const isGated = (node: ToolNode): boolean => node.status === "pending_approval" || node.status === "awaiting_answer";

/** Browser answered that nothing is done until the person acts. The answer stays in history after they have. */
const answeredWaiting = (node: ToolNode): boolean =>
    node.status === "success" && resultText(node.result).startsWith(WAITING_PREFIX);

function hostOf(url: string | undefined): string | null {
    if (!url) return null;
    try {
        return new URL(url).host || null;
    } catch {
        return null;
    }
}

/**
 * `stillWaiting`: nothing but the agent's own words follows the series, so its last call's "waiting for the person"
 * answer is still the state of things. Any call, message or notice after it means the person has acted or the
 * agent has moved on, and an old answer must not hold the line in the waiting colour for ever.
 */
function seriesOf(calls: ToolNode[], stillWaiting: boolean): ToolSeries {
    const last = calls[calls.length - 1];
    const steps = calls.map(
        (node): ToolSeriesStep => ({
            id: node.id,
            get label() { return toolDetailOf(node) || t("browserSeries.name"); },
            status: node.status,
            waiting: isGated(node) || (node === last && stillWaiting && answeredWaiting(node)),
        })
    );
    let site: string | null = null;
    for (const call of calls) site = hostOf(param(call, "url")) ?? site;
    const attention = steps.some((s) => s.waiting) ? "waiting" : steps.some((s) => s.status === "failed") ? "failed" : null;
    return { site, steps, attention };
}

interface Cached {
    members: readonly DocumentNode[];
    open: boolean;
    stillWaiting: boolean;
    node: HiddenRunNode;
}
/** The line built for a series, kept per first call so an unchanged series keeps its row's identity across flushes. */
const BUILT = new WeakMap<object, Cached>();

function runNode(members: DocumentNode[], calls: ToolNode[], pinned: ReadonlySet<string>, stillWaiting: boolean): HiddenRunNode {
    const id = hiddenRunId(members[0].id);
    // A call the provider gated opens the run: its decision panel is on its row, not to be left behind a click.
    const open = pinned.has(id) || calls.some(isGated);
    const cached = BUILT.get(members[0]);
    const same = (c: Cached) =>
        c.open === open &&
        c.stillWaiting === stillWaiting &&
        c.members.length === members.length &&
        c.members.every((m, i) => m === members[i]);
    if (cached && same(cached)) return cached.node;
    const series = seriesOf(calls, stillWaiting);
    const thoughts = members.length - calls.length;
    const node: HiddenRunNode = {
        type: "hidden_run",
        id,
        counts: [
            { kind: "tool", count: calls.length },
            ...(thoughts > 0 ? [{ kind: "thinking" as const, count: thoughts }] : []),
        ],
        failed: calls.filter((c) => c.status === "failed").length,
        open,
        hiddenIds: members.map((m) => m.id),
        series,
    };
    BUILT.set(members[0], { members, open, stillWaiting, node });
    return node;
}

/**
 * `nodes` with every run of two or more Browser calls folded into one line (an open run is followed by its rows). `pinned`
 * is the pane's pinned ids: a run is open when its own id is pinned.
 */
export function foldToolSeries(nodes: DocumentNode[], pinned: ReadonlySet<string>): DocumentNode[] {
    let out: DocumentNode[] | null = null;
    let i = 0;
    while (i < nodes.length) {
        const first = nodes[i];
        // The rows an open hidden run shows again are that run's own: they stay as they are, so the run keeps its ids and a revealed row stays a row.
        if (first.type === "hidden_run" && first.open) {
            const stop = Math.min(nodes.length, i + 1 + first.hiddenIds.length);
            if (out) out.push(...nodes.slice(i, stop));
            i = stop;
            continue;
        }
        let end = i + 1;
        let calls: ToolNode[] = [];
        let members: DocumentNode[] = [];
        if (isBrowserCall(first)) {
            calls = [first];
            members = [first];
            let pane = param(first, "pane");
            let between: DocumentNode[] = [];
            for (let j = i + 1; j < nodes.length; j++) {
                const next = nodes[j];
                if (isThinking(next)) {
                    between.push(next);
                    continue;
                }
                if (!isBrowserCall(next)) break;
                const nextPane = param(next, "pane");
                if (pane && nextPane && pane !== nextPane) break;
                pane ??= nextPane;
                calls.push(next);
                members.push(...between, next);
                between = [];
                end = j + 1;
            }
        }
        if (calls.length < 2) {
            out?.push(first);
            i++;
            continue;
        }
        // The first row that differs from the input starts the copy; a document with no series is returned as it is.
        out ??= nodes.slice(0, i);
        let stillWaiting = true;
        for (let k = end; k < nodes.length && stillWaiting; k++) {
            stillWaiting = nodes[k].type === "markdown" && !isThinking(nodes[k]);
        }
        const run = runNode(members, calls, pinned, stillWaiting);
        out.push(run);
        if (run.open) out.push(...members);
        i = end;
    }
    return out ?? nodes;
}

/** The word for a step's state on the line and in the hover list. */
export function stepStateText(step: Pick<ToolSeriesStep, "status" | "waiting">): string {
    if (step.waiting) return t("toolSeries.waiting");
    switch (step.status) {
        case "running":
            return t("toolSeries.running");
        case "success":
            return t("swarm.background.done");
        case "failed":
            return t("swarm.background.failed");
        case "denied":
            return t("toolSeries.denied");
        case "canceled":
            return t("swarm.background.stopped");
        default:
            return step.status;
    }
}
