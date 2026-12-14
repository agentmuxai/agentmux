// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Rows that repeat, folded into one live line. Two kinds fold here, both into a `hidden_run` node the
 * line draws from its `series`:
 *
 * - A series of Browser calls: a sign-in or a settings change is fifteen to thirty Browser calls
 *   (open, snapshot, find, click, fill, wait, ...); two or more in a row, on one pane, with nothing
 *   else between, fold into one line that names the site and the latest call. A thinking block between
 *   two calls does not end the series (the model thinks between most calls): it folds in.
 * - A repeat of one call: two or more consecutive rows of the same tool that read the same on the line
 *   (the visible header — tool name, file range and argument — is equal) fold into one line with a
 *   step count, the way a browser console counts a repeated message. Only another row, or a call that
 *   reads differently, ends the group; a call the provider gated never folds, because its decision
 *   panel is on its own row.
 *
 * A view-layer derivation like `deriveDisplayNodes` (verbosity.ts): the stored rows, history, search and
 * copy stay complete, and the line opens in place the way a run of hidden rows does (same pin, same id
 * scheme), its rows keeping their own expandable ToolBlock.
 */

import { t } from "@/app/i18n/i18n";
import { toolDetailOf, toolNameOf } from "../../../agent-model/tool-descriptors";
import type { DocumentNode, HiddenRunNode, ToolNode, ToolSeries, ToolSeriesStep } from "../../../agent-model/types";
import { toolHeaderParts } from "../components/tool-header";
import { hiddenRunId } from "./verbosity";

/** What a Browser answer starts with when nothing has happened yet because the person must act (crates/mcp browser_waiting). */
const WAITING_PREFIX = "Waiting for the person";

export const isBrowserCall = (node: DocumentNode): node is ToolNode & { type: "tool" } =>
    node.type === "tool" && /^(?:mcp__agentmux__)?Browser$/.test(toolNameOf(node));

/** A thinking block (not a cancelled one), which a Browser series folds in when calls follow it. */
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

/**
 * What makes two rows read the same on the line: the tool's raw name, its file range and its argument,
 * which are the whole of the header (`toolHeaderParts`). A gated call's decision panel is on its own
 * row, and an answered question renders as the person's message, so neither ever folds with another
 * call: null means "this row starts and ends its own group".
 */
function repeatKey(node: ToolNode): string | null {
    if (isGated(node) || node.toolName === "AskUserQuestion") return null;
    const header = toolHeaderParts(node);
    return [toolNameOf(node), header.range ?? "", header.detail].join("\u0000");
}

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

/**
 * The series of a repeat group: its rows all read the same, so the line takes its header from the first
 * one and the steps carry only what differs (which row, and how it ended).
 */
function repeatSeriesOf(calls: ToolNode[]): ToolSeries {
    const steps = calls.map(
        (node): ToolSeriesStep => ({ id: node.id, label: "", status: node.status, waiting: false })
    );
    return {
        site: null,
        header: toolHeaderParts(calls[0]),
        steps,
        attention: steps.some((s) => s.status === "failed") ? "failed" : null,
    };
}

/** A run of rows that fold: its calls, every row it hides (calls and any thoughts between), and where the run ends. */
interface Group {
    calls: ToolNode[];
    members: DocumentNode[];
    end: number;
}

interface Cached {
    members: readonly DocumentNode[];
    open: boolean;
    stillWaiting: boolean;
    node: HiddenRunNode;
}
/** The line built for a run, kept per first row so an unchanged run keeps its row's identity across flushes. */
const BUILT = new WeakMap<object, Cached>();

function builtRun(members: DocumentNode[], open: boolean, stillWaiting: boolean, build: () => HiddenRunNode): HiddenRunNode {
    const cached = BUILT.get(members[0]);
    const same = (c: Cached) =>
        c.open === open &&
        c.stillWaiting === stillWaiting &&
        c.members.length === members.length &&
        c.members.every((m, i) => m === members[i]);
    if (cached && same(cached)) return cached.node;
    const node = build();
    BUILT.set(members[0], { members, open, stillWaiting, node });
    return node;
}

function seriesRunNode(members: DocumentNode[], calls: ToolNode[], pinned: ReadonlySet<string>, stillWaiting: boolean): HiddenRunNode {
    const id = hiddenRunId(members[0].id);
    // A call the provider gated opens the run: its decision panel is on its row, not to be left behind a click.
    // A call the person pinned open opens it too: its output must not disappear into a closed line.
    const open = pinned.has(id) || calls.some(isGated) || calls.some((c) => pinned.has(c.id));
    return builtRun(members, open, stillWaiting, () => {
        const series = seriesOf(calls, stillWaiting);
        const thoughts = members.length - calls.length;
        return {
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
    });
}

function repeatRunNode(members: DocumentNode[], calls: ToolNode[], pinned: ReadonlySet<string>): HiddenRunNode {
    const id = hiddenRunId(members[0].id);
    // The run's own id, or a call pinned open while it is on screen: the pinned output must not disappear
    // into a closed line when an identical call arrives right after it.
    const open = pinned.has(id) || calls.some((c) => pinned.has(c.id));
    return builtRun(members, open, false, () => ({
        type: "hidden_run",
        id,
        counts: [{ kind: "tool", count: calls.length }],
        failed: calls.filter((c) => c.status === "failed").length,
        open,
        hiddenIds: members.map((m) => m.id),
        series: repeatSeriesOf(calls),
    }));
}

/** Two or more Browser calls in a row on one pane (a thought between them folds in); null for fewer. */
function browserGroup(nodes: DocumentNode[], i: number): Group | null {
    const first = nodes[i] as ToolNode;
    const calls: ToolNode[] = [first];
    const members: DocumentNode[] = [first];
    let end = i + 1;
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
    return calls.length >= 2 ? { calls, members, end } : null;
}

/** Two or more calls in a row that read the same on the line; `key` is the first call's repeatKey. */
function repeatGroup(nodes: DocumentNode[], i: number, key: string): Group {
    const calls: ToolNode[] = [nodes[i] as ToolNode];
    let end = i + 1;
    while (end < nodes.length) {
        const next = nodes[end];
        if (next.type !== "tool" || repeatKey(next) !== key) break;
        calls.push(next);
        end++;
    }
    return { calls, members: calls, end };
}

/** Whether only the agent's own words (thoughts included) follow the run at `end`. */
function stillWaitingAfter(nodes: DocumentNode[], end: number): boolean {
    let stillWaiting = true;
    for (let k = end; k < nodes.length && stillWaiting; k++) {
        stillWaiting = nodes[k].type === "markdown" && !isThinking(nodes[k]);
    }
    return stillWaiting;
}

/**
 * `nodes` with every run of two or more Browser calls, or of two or more calls that read the same,
 * folded into one line (an open run is followed by its rows). `pinned` is the pane's pinned ids: a run
 * is open when its own id is pinned, or when one of its calls is (the person opened that row).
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
        // A Browser series is richer than a repeat group (the site and every step's own label), so it wins.
        const browser = isBrowserCall(first) ? browserGroup(nodes, i) : null;
        if (browser) {
            out ??= nodes.slice(0, i);
            const run = seriesRunNode(browser.members, browser.calls, pinned, stillWaitingAfter(nodes, browser.end));
            out.push(run);
            if (run.open) out.push(...browser.members);
            i = browser.end;
            continue;
        }
        if (first.type === "tool") {
            const key = repeatKey(first);
            const repeat = key ? repeatGroup(nodes, i, key) : null;
            if (repeat && repeat.calls.length >= 2) {
                out ??= nodes.slice(0, i);
                const run = repeatRunNode(repeat.members, repeat.calls, pinned);
                out.push(run);
                if (run.open) out.push(...repeat.members);
                i = repeat.end;
                continue;
            }
        }
        out?.push(first);
        i++;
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
