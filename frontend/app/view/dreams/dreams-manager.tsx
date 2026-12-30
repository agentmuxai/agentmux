// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// DreamsManager: Memory → Dreams, the record of the passes that tidy what agents remember
// (docs/specs/SPEC_DREAMS_BACKGROUND_MEMORY_ORGANIZING_2026_11_27.md §9). It lists the dreams, newest first, and opens
// one to show what it read and what it proposes per file; a ready dream is applied or rejected there, and an applied
// one reverted. The record is the person's, so srv hands it to the AgentMux window only.
// reactive-coverage: one-shot nothing in srv announces a change of the record yet (the runner is not built); the list is read each time the section is opened, Load more continues it, and a decision made here updates its own row

import { createEffect, createSignal, For, onCleanup, onMount, Show, type JSX, type Setter } from "solid-js";
import { Button, EmptyState, Notice, PaneBody, PaneScroll, Pill } from "@/app/element/ui";
import { formatLocale, t } from "@/app/i18n/i18n";
import { RpcApi, type AgentDefinition } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import {
    MEMORY_DREAMS_GROUP_KEY,
    MEMORY_SECTION_KEY,
    memoryDreamsGroupOf,
    type MemoryDreamsGroup,
    type MemorySection,
} from "@/app/store/section-panes";
import type { SectionPaneModel } from "@/app/view/section-pane/section-pane";
import type { DreamDecisionResult } from "@/types/rpc/DreamDecisionResult";
import type { DreamGetResult } from "@/types/rpc/DreamGetResult";
import type { DreamOpView } from "@/types/rpc/DreamOpView";
import type { DreamRestoreFile } from "@/types/rpc/DreamRestoreFile";
import type { DreamView } from "@/types/rpc/DreamView";
import { useAgentDefinitions } from "@/app/view/agent/components/AgentPicker";
import { diffLineClass, diffLines, lineDiff } from "@/app/view/memory-editor/line-diff";
import {
    appendPage,
    CHECKS,
    costOf,
    decisionsFor,
    dreamableAgents,
    errorText,
    type Decision,
    DREAMS_PAGE,
    filesTouched,
    find,
    holdReason,
    hasOpenDream,
    listOf,
    mergeFresh,
    nextCursor,
    type OpDecision,
    opDecisionsFor,
    OPS,
    problemsOf,
    allDropped,
    REFRESH_MS,
    SECOND_MODEL_MS,
    REFUSERS,
    sizeChange,
    skippedWhy,
    STATES,
    TRIGGERS,
    usdText,
} from "./dreams-model";
import { DreamPassControls, DreamTopControls } from "./dreams-controls";
import { DreamMetricsManager } from "./dream-metrics-manager";
import { DreamsGroup } from "./dreams-group";
import { DreamGroupsPanel } from "./dream-groups-panel";
import { HistoryLayerManager } from "./history-layer-manager";
import "./dreams-manager.scss";



function CostText(props: { dream: DreamView }): JSX.Element {
    const cost = () => costOf(props.dream);
    return (
        <>
            <Show when={cost().kind !== "none"}>
                <span>
                    {t("memory.dreams.tokens", { input: props.dream.input_tokens, output: props.dream.output_tokens })}
                </span>
            </Show>
            <Show when={cost().kind === "usd"}>
                <span>{usdText(props.dream.cost_usd)}</span>
            </Show>
            <Show when={cost().kind === "quota"}>
                <span>{t("memory.dreams.costQuota")}</span>
            </Show>
        </>
    );
}

/** What the checks said of an operation: the verdict, who refused it and why, and the problems the checker named. */
function CheckView(props: { op: DreamOpView }): JSX.Element {
    const check = () => find(CHECKS, props.op.check);
    const by = () => find(REFUSERS, props.op.check_by);
    const problems = () => problemsOf(props.op.check_problems);
    return (
        <Show when={check()}>
            {(c) => (
                <div class="dreams-op-check">
                    <Pill tone={c().tone}>{t(c().labelKey)}</Pill>
                    <Show when={by()}>{(b) => <span class="dreams-op-by">{t(b().labelKey)}</span>}</Show>
                    <Show when={props.op.checker_model}>
                        <span class="dreams-op-model">{t("memory.dreams.check.model", { model: props.op.checker_model })}</span>
                    </Show>
                    <Show when={props.op.check_why}>
                        <p class="dreams-op-why">{props.op.check_why}</p>
                    </Show>
                    <For each={problems()}>
                        {(p) => (
                            <p class="dreams-op-problem">
                                <span class="dreams-op-problem-kind">{p.kind}</span> {p.note}
                                <Show when={p.quote}>
                                    <q class="dreams-op-problem-quote">{p.quote}</q>
                                    <Show when={!p.checked}>
                                        <span class="dreams-op-problem-unchecked">{t("memory.dreams.check.quoteUnchecked")}</span>
                                    </Show>
                                </Show>
                            </p>
                        )}
                    </For>
                </div>
            )}
        </Show>
    );
}

type OpAction = OpDecision | "restore";

const OP_LABELS: Record<OpAction, string> = {
    undo: "memory.dreams.op.undo",
    applyAnyway: "memory.dreams.op.applyAnyway",
    restore: "memory.dreams.op.restore",
};

/** What a restore would write when an undo stopped at edited files: for every file it changes, what it holds now against
 * what it would hold, as srv read them. */
function RestorePanel(props: {
    plan: DreamRestoreFile[];
    files: string[];
    busy: boolean;
    disabled: boolean;
    onRestore: () => void;
    onCancel: () => void;
}): JSX.Element {
    return (
        <div class="dreams-restore">
            <Notice tone="warning">{t("memory.dreams.restore.explain", { files: props.files.join(", ") })}</Notice>
            <For each={props.plan}>
                {(f) => (
                    <div class="dreams-restore-file">
                        <p class="dreams-op-file">
                            {f.restored === null
                                ? t("memory.dreams.restore.removes", { file: f.file })
                                : f.current === null
                                  ? t("memory.dreams.restore.creates", { file: f.file })
                                  : f.file}
                        </p>
                        <pre class="dreams-op-diff">
                            <For each={diffLines(lineDiff(f.current ?? "", f.restored ?? ""))}>
                                {(line) => <div class={diffLineClass(line)}>{line || " "}</div>}
                            </For>
                        </pre>
                    </div>
                )}
            </For>
            <div class="dreams-decisions">
                <Button density="compact" tone="accent" busy={props.busy} disabled={props.disabled} onClick={props.onRestore}>
                    {t(OP_LABELS.restore)}
                </Button>
                <Button density="compact" disabled={props.disabled} onClick={props.onCancel}>
                    {t("memory.dreams.restore.cancel")}
                </Button>
            </div>
        </div>
    );
}

function OpView(props: {
    op: DreamOpView;
    dreamId: string;
    dreamState: string;
    /** Whether the whole dream's Apply has an operation to apply: one no check refused. */
    wholeApplies: boolean;
    onChanged: (r: DreamDecisionResult) => Promise<void>;
}): JSX.Element {
    const flags = () => listOf(props.op.flags);
    const merged = () => listOf(props.op.merged_from);
    const change = () => sizeChange(props.op);
    const opName = () => {
        const known = find(OPS, props.op.op);
        return known ? t(known.labelKey) : props.op.op;
    };
    const [busy, setBusy] = createSignal<OpAction | null>(null);
    const [failed, setFailed] = createSignal<string | null>(null);
    // The files an undo stopped at: the person is shown what a restore would write, and chooses it or not.
    const [stale, setStale] = createSignal<string[]>([]);
    const [plan, setPlan] = createSignal<DreamRestoreFile[]>([]);
    // The files an apply stopped at: nothing was applied, so there is nothing to restore.
    const [moved, setMoved] = createSignal<string[]>([]);
    const run = (what: OpAction) => {
        setBusy(what);
        setFailed(null);
        setMoved([]);
        const cmd = { id: props.dreamId, op_id: props.op.id };
        const call =
            what === "applyAnyway"
                ? RpcApi.DreamApplyCommand(TabRpcClient, cmd)
                : RpcApi.DreamRevertCommand(TabRpcClient, what === "restore" ? { ...cmd, restore: true } : cmd);
        call.then(
            (r) => {
                // Only an undo that a file stopped offers a restore; an apply that a file stopped only says so.
                if (what === "applyAnyway") setMoved(r.stale);
                else {
                    setPlan(r.restore_plan ?? []);
                    setStale(r.stale);
                }
                // Nothing changed when a file stopped it: the panel stays, and the operations are not read again under it.
                return r.stale.length > 0 ? Promise.resolve() : props.onChanged(r);
            },
            (e) => setFailed(t("memory.dreams.decision.failed", { what: t(OP_LABELS[what]).toLowerCase(), error: errorText(e) }))
        ).finally(() => setBusy(null));
    };
    return (
        <li class="dreams-op" classList={{ "is-undone": props.op.undone }}>
            <div class="dreams-op-head">
                <span class="dreams-op-kind">{opName()}</span>
                <span class="dreams-op-file">{props.op.filename}</span>
                <span class="dreams-op-size">{t("memory.dreams.sizeChange", { chars: change() > 0 ? `+${change()}` : String(change()) })}</span>
                <For each={flags()}>{(flag) => <Pill tone="warn">{flag}</Pill>}</For>
                <Show when={props.op.undone}>
                    <Pill tone="neutral">{t("memory.dreams.op.undone")}</Pill>
                </Show>
            </div>
            <Show when={merged().length > 0}>
                <div class="dreams-op-merged">{t("memory.dreams.mergedFrom", { files: merged().join(", ") })}</div>
            </Show>
            <Show when={props.op.reason}>
                <p class="dreams-op-reason">{props.op.reason}</p>
            </Show>
            <CheckView op={props.op} />
            <pre class="dreams-op-diff">
                <For each={diffLines(lineDiff(props.op.base_text, props.op.new_text))}>
                    {(line) => <div class={diffLineClass(line)}>{line || " "}</div>}
                </For>
            </pre>
            <Show when={failed()}>
                <Notice tone="danger">{failed()}</Notice>
            </Show>
            <Show when={moved().length > 0}>
                <Notice tone="warning">{t("memory.dreams.decision.stale", { files: moved().join(", ") })}</Notice>
            </Show>
            <Show when={stale().length > 0}>
                <RestorePanel
                    plan={plan()}
                    files={stale()}
                    busy={busy() === "restore"}
                    disabled={busy() !== null}
                    onRestore={() => run("restore")}
                    onCancel={() => setStale([])}
                />
            </Show>
            <Show when={stale().length === 0 && opDecisionsFor(props.dreamState, props.op, props.wholeApplies).length > 0}>
                <div class="dreams-decisions">
                    <For each={opDecisionsFor(props.dreamState, props.op, props.wholeApplies)}>
                        {(kind) => (
                            <Button density="compact" busy={busy() === kind} disabled={busy() !== null} onClick={() => run(kind)}>
                                {t(OP_LABELS[kind])}
                            </Button>
                        )}
                    </For>
                </div>
            </Show>
        </li>
    );
}

const DECISION_LABELS: Record<Decision, string> = {
    apply: "memory.dreams.decision.apply",
    reject: "memory.dreams.decision.reject",
    revert: "memory.dreams.decision.revert",
};

/** Asks srv to carry out what the person decided; the answer says the dream's new state, or the files that stopped it. */
function decide(kind: Decision, id: string): Promise<DreamDecisionResult> {
    const cmd = { id };
    if (kind === "apply") return RpcApi.DreamApplyCommand(TabRpcClient, cmd);
    if (kind === "reject") return RpcApi.DreamRejectCommand(TabRpcClient, cmd);
    return RpcApi.DreamRevertCommand(TabRpcClient, cmd);
}

function DreamDetail(props: { dream: DreamView; state: string; onState: (state: string) => void }): JSX.Element {
    const [got, setGot] = createSignal<DreamGetResult | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [deciding, setDeciding] = createSignal<Decision | null>(null);
    const [stale, setStale] = createSignal<string[]>([]);
    const [failed, setFailed] = createSignal<string | null>(null);
    onMount(() => {
        RpcApi.DreamGetCommand(TabRpcClient, { id: props.dream.id }).then(setGot, (e) => setError(errorText(e)));
    });
    // What a decision about the dream or one of its operations left: the row's new state, and the operations as they are now.
    const changed = (r: DreamDecisionResult): Promise<void> => {
        props.onState(r.state);
        // A re-read that fails is shown too: the row says the new state, and the operations are the old ones.
        return RpcApi.DreamGetCommand(TabRpcClient, { id: props.dream.id }).then(
            (g) => {
                setGot(g);
            },
            (e) => {
                setError(errorText(e));
            }
        );
    };
    const decisions = () =>
        decisionsFor(
            { state: props.state, memory_kind: props.dream.memory_kind, hold_reason: got()?.dream.hold_reason ?? props.dream.hold_reason },
            got()?.ops
        );
    const choose = (kind: Decision) => {
        setDeciding(kind);
        setFailed(null);
        setStale([]);
        decide(kind, props.dream.id)
            .then(
                (r) => {
                    setStale(r.stale);
                    // The operations carry what each one wrote once it is applied: read the dream again.
                    return changed(r);
                },
                (e) => {
                    setFailed(t("memory.dreams.decision.failed", { what: t(DECISION_LABELS[kind]).toLowerCase(), error: errorText(e) }));
                    // An apply that stopped part way changes what can be decided: read the dream again.
                    return changed({ state: props.state, steps: 0, stale: [], restore_plan: [] });
                }
            )
            .finally(() => setDeciding(null));
    };
    return (
        <div class="dreams-detail">
            <Show when={error()}>
                <Notice tone="danger">{t("memory.dreams.loadError", { error: error() })}</Notice>
            </Show>
            <Show when={failed()}>
                <Notice tone="danger">{failed()}</Notice>
            </Show>
            <Show when={stale().length > 0}>
                <Notice tone="warning">{t("memory.dreams.decision.stale", { files: stale().join(", ") })}</Notice>
            </Show>
            <Show when={decisions().length > 0}>
                <div class="dreams-decisions">
                    <For each={decisions()}>
                        {(kind) => (
                            <Button
                                density="compact"
                                tone={kind === "apply" ? "accent" : undefined}
                                busy={deciding() === kind}
                                disabled={deciding() !== null}
                                onClick={() => choose(kind)}
                            >
                                {t(DECISION_LABELS[kind])}
                            </Button>
                        )}
                    </For>
                </div>
            </Show>
            <Show when={got()}>
                {(g) => (
                    <>
                        <Show when={g().dream.error}>
                            <Notice tone="danger">{g().dream.error}</Notice>
                        </Show>
                        <Show when={g().ops.length === 0 && !g().dream.error && !(props.state === "applied" && allDropped(g().dream.caps_hit))}>
                            <p class="dreams-detail-none">{t(allDropped(g().dream.caps_hit) ? "memory.dreams.allDropped" : "memory.dreams.noProposals")}</p>
                        </Show>
                        <Show when={g().ops.length > 0}>
                            <p class="dreams-detail-files">
                                {t("memory.dreams.files", { count: filesTouched(g().ops).length })}
                            </p>
                            <ul class="dreams-ops">
                                <For each={g().ops}>
                                    {(op) => <OpView op={op} dreamId={props.dream.id} dreamState={props.state} wholeApplies={g().ops.some((o) => o.check !== "refused")} onChanged={changed} />}
                                </For>
                            </ul>
                        </Show>
                    </>
                )}
            </Show>
        </div>
    );
}

/** One dream of the list: its head, why it is held, and the open detail. */
function DreamRow(props: {
    dream: DreamView;
    whose: string;
    /** Set when an agent started it, to say so in place of the trigger. */
    startedBy: string | null;
    when: string;
    state: string;
    open: boolean;
    onToggle: () => void;
    onState: (state: string) => void;
}): JSX.Element {
    const d = props.dream;
    const state = () => find(STATES, props.state);
    const trigger = () => find(TRIGGERS, d.trigger_kind);
    const hold = () => holdReason(d.hold_reason);
    return (
        <li class="dreams-row" classList={{ "is-open": props.open }}>
            <Button
                variant="row"
                class="dreams-row-head"
                pressed={props.open}
                aria-expanded={props.open}
                onClick={props.onToggle}
            >
                <span class="dreams-row-when">{props.when}</span>
                <span class="dreams-row-whose">{props.whose}</span>
                <span class="dreams-row-trigger">
                    {props.startedBy !== null
                        ? t("memory.dreams.trigger.startedBy", { name: props.startedBy })
                        : trigger()
                          ? t(trigger()!.labelKey)
                          : d.trigger_kind}
                </span>
                <Pill tone={state()?.tone ?? "neutral"}>{state() ? t(state()!.labelKey) : props.state}</Pill>
                <span class="dreams-row-cost">
                    <CostText dream={d} />
                </span>
            </Button>
            <Show when={props.state === "applied" && allDropped(d.caps_hit)}>
                <div class="dreams-row-hold">{t("memory.dreams.allDropped")}</div>
            </Show>
            <Show when={props.state === "held" && d.hold_reason}>
                <div class="dreams-row-hold">
                    {hold()
                        ? t(hold()!.labelKey)
                        : skippedWhy(d.hold_reason) !== null
                          ? t("memory.dreams.hold.skipped", { why: skippedWhy(d.hold_reason) })
                          : d.hold_reason}
                </div>
            </Show>
            <Show when={props.open}>
                <DreamDetail dream={d} state={props.state} onState={props.onState} />
            </Show>
        </li>
    );
}

function DreamsList(props: {
    dreams: DreamView[];
    loading: boolean;
    error: string | null;
    more: { before_ms: number; before_id: string } | undefined;
    open: string | null;
    decided: Record<string, string>;
    whose: (d: DreamView) => string;
    startedBy: (d: DreamView) => string | null;
    when: (ms: number) => string;
    onToggle: (id: string) => void;
    onState: (id: string, state: string) => void;
    onLoad: (cursor?: { before_ms: number; before_id: string }) => void;
}): JSX.Element {
    return (
        <>
            <Show when={props.error}>
                <Notice tone="danger">{t("memory.dreams.loadError", { error: props.error })}</Notice>
            </Show>
            <Show when={!props.loading && props.dreams.length === 0 && !props.error}>
                <EmptyState icon="moon">{t("memory.dreams.empty")}</EmptyState>
            </Show>
            <ul class="dreams-list">
                <For each={props.dreams}>
                    {(d) => (
                        <DreamRow
                            dream={d}
                            whose={props.whose(d)}
                            startedBy={props.startedBy(d)}
                            when={props.when(d.created_at_ms)}
                            state={props.decided[d.id] ?? d.state}
                            open={props.open === d.id}
                            onToggle={() => props.onToggle(d.id)}
                            onState={(state) => props.onState(d.id, state)}
                        />
                    )}
                </For>
            </ul>
            <Show when={props.more}>
                {(cursor) => (
                    <Button density="compact" disabled={props.loading} onClick={() => props.onLoad(cursor())}>
                        {t("memory.dreams.loadMore")}
                    </Button>
                )}
            </Show>
        </>
    );
}

const isDreamsGroup = (value: unknown): value is MemoryDreamsGroup => value === "passes" || value === "groups" || value === "history" || value === "metrics";

const dreamWhose = (d: DreamView, agents: AgentDefinition[]): string => {
    if (d.memory_kind === "global") return t("memory.dreams.memory.global");
    const a = agents.find((x) => x.id === d.agent_id);
    return a?.name || a?.slug || d.agent_id;
};

/** The agent that started a pass with "All agents" (`all:<slug>@<time>`); null when it was the person or no one asked. */
const dreamStartedBy = (d: DreamView, agents: AgentDefinition[]): string | null => {
    if (!d.requested_by.startsWith("all:")) return null;
    const slug = d.requested_by.slice("all:".length).split("@")[0];
    if (slug === "person") return null;
    return agents.find((a) => a.slug === slug)?.name || slug;
};

const dreamWhen = (ms: number): string => new Date(ms).toLocaleString(formatLocale());

/** The open/mounted state of Dreams' three collapsible groups, and opening one from old section ids or a link's group. */
function createDreamsGroups(pane?: SectionPaneModel<MemorySection>) {
    const [open, setOpen] = createSignal<ReadonlySet<MemoryDreamsGroup>>(new Set(["passes"]));
    const [mounted, setMounted] = createSignal<ReadonlySet<MemoryDreamsGroup>>(new Set(["passes"]));
    const openOnly = (g: MemoryDreamsGroup) => {
        setOpen(new Set([g]));
        setMounted((prev) => new Set(prev).add(g));
    };
    const toggle = (g: MemoryDreamsGroup) => {
        setOpen((prev) => {
            const next = new Set(prev);
            if (next.has(g)) next.delete(g);
            else next.add(g);
            return next;
        });
        setMounted((prev) => new Set(prev).add(g));
    };
    createEffect(() => {
        const meta = pane?.meta?.();
        if (!meta) return;
        const raw = meta[MEMORY_SECTION_KEY];
        const wanted = meta[MEMORY_DREAMS_GROUP_KEY];
        const group = isDreamsGroup(wanted) ? wanted : typeof raw === "string" ? memoryDreamsGroupOf(raw) : null;
        if (!group) return;
        openOnly(group);
        if (isDreamsGroup(wanted)) pane?.setMeta({ [MEMORY_DREAMS_GROUP_KEY]: null });
    });
    return { isOpen: (g: MemoryDreamsGroup) => open().has(g), isMounted: (g: MemoryDreamsGroup) => mounted().has(g), toggle };
}

/** A dream still open that the first page does not hold (loaded by "Load more", or pushed out of it) is read by itself,
 * so that its row ends too and the reading stops. */
function readLeftOut(dreams: DreamView[], page: DreamView[], setDreams: Setter<DreamView[]>): void {
    const inPage = new Set(page.map((d) => d.id));
    for (const d of dreams) {
        if (inPage.has(d.id) || !hasOpenDream([d])) continue;
        RpcApi.DreamGetCommand(TabRpcClient, { id: d.id }).then(
            (got) => setDreams((list) => mergeFresh(list, [got.dream])),
            () => {}
        );
    }
}

/** The groups under Passes: the dream groups, the history dream and the metrics. */
function DreamsOtherGroups(props: { groups: ReturnType<typeof createDreamsGroups>; pane?: SectionPaneModel<MemorySection> }): JSX.Element {
    const groups = props.groups;
    return (
        <>
            <DreamsGroup
                id="groups"
                label={t("memory.dreams.group.groups")}
                description={t("memory.dreams.groups.explainer")}
                open={groups.isOpen("groups")}
                mounted={groups.isMounted("groups")}
                onToggle={() => groups.toggle("groups")}
            >
                {() => <DreamGroupsPanel />}
            </DreamsGroup>
            <DreamsGroup
                id="history"
                label={t("memory.dreams.group.history")}
                description={t("memory.history.explainer")}
                open={groups.isOpen("history")}
                mounted={groups.isMounted("history")}
                onToggle={() => groups.toggle("history")}
            >
                {() => <HistoryLayerManager embedded paneBlockId={props.pane?.blockId} />}
            </DreamsGroup>
            <DreamsGroup
                id="metrics"
                label={t("memory.dreams.group.metrics")}
                description={t("memory.metrics.explainer")}
                open={groups.isOpen("metrics")}
                mounted={groups.isMounted("metrics")}
                onToggle={() => groups.toggle("metrics")}
            >
                {() => <DreamMetricsManager embedded />}
            </DreamsGroup>
        </>
    );
}

/** While the pane stays open: reads the list again for the dreams that are waiting, and asks whether a second model can
 * still check a pass. */
function keepFresh(dreams: () => DreamView[], setDreams: Setter<DreamView[]>, setSecondModel: Setter<boolean | null>): void {
    // A dream asked for runs on srv's own timer, a minute or so later: while one is queued or running, the first page
    // is read again quietly, so its row reaches Ready (and Apply appears) without the pane being opened again.
    const refreshOpen = () => {
        if (!hasOpenDream(dreams())) return;
        RpcApi.DreamsListCommand(TabRpcClient, { limit: DREAMS_PAGE }).then(
            (r) => {
                setSecondModel(r.second_model);
                setDreams((list) => mergeFresh(list, r.dreams));
                readLeftOut(dreams(), r.dreams, setDreams);
            },
            () => {}
        );
    };
    const timer = setInterval(refreshOpen, REFRESH_MS);
    // A key added to or taken from the Vault changes what a mode the person has not chosen means, with no dream to wait for.
    const secondTimer = setInterval(() => {
        if (hasOpenDream(dreams())) return;
        RpcApi.DreamsListCommand(TabRpcClient, { limit: 1 }).then(
            (r) => setSecondModel(r.second_model),
            () => {}
        );
    }, SECOND_MODEL_MS);
    onCleanup(() => {
        clearInterval(timer);
        clearInterval(secondTimer);
    });
}

export function DreamsManager(props: { pane?: SectionPaneModel<MemorySection> } = {}): JSX.Element {
    const [dreams, setDreams] = createSignal<DreamView[]>([]);
    const [more, setMore] = createSignal<{ before_ms: number; before_id: string } | undefined>();
    const [loading, setLoading] = createSignal(true);
    const [error, setError] = createSignal<string | null>(null);
    const [open, setOpen] = createSignal<string | null>(null);
    // The state a decision made here left a dream in. The row keeps its object, so an open dream stays open.
    const [decided, setDecided] = createSignal<Record<string, string>>({});
    // Whether a second model can check a pass: what a mode the person has not chosen means. `null` until srv has said.
    const [secondModel, setSecondModel] = createSignal<boolean | null>(null);
    const [agents] = useAgentDefinitions();
    const groups = createDreamsGroups(props.pane);

    const load = (cursor?: { before_ms: number; before_id: string }) => {
        setLoading(true);
        setError(null);
        RpcApi.DreamsListCommand(TabRpcClient, { limit: DREAMS_PAGE, ...cursor })
            .then(
                (r) => {
                    setSecondModel(r.second_model);
                    setDreams((list) => (cursor ? appendPage(list, r.dreams) : r.dreams));
                    setMore(nextCursor(r.dreams));
                },
                (e) => setError(errorText(e))
            )
            .finally(() => setLoading(false));
    };
    onMount(() => load());

    keepFresh(dreams, setDreams, setSecondModel);

    return (
        <PaneBody class="dreams-manager">
            <PaneScroll>
                <DreamTopControls secondModel={secondModel()} />
                <p class="dreams-explainer">{t("memory.dreams.explainer")}</p>
                <DreamsGroup
                    id="passes"
                    label={t("memory.dreams.group.passes")}
                    description={t("memory.dreams.group.passesTip")}
                    count={dreams().length}
                    open={groups.isOpen("passes")}
                    mounted={groups.isMounted("passes")}
                    onToggle={() => groups.toggle("passes")}
                >
                    {() => (
                        <>
                            <DreamPassControls agents={dreamableAgents(agents())} secondModel={secondModel()} onQueued={() => load()} />
                            <DreamsList
                                dreams={dreams()}
                                loading={loading()}
                                error={error()}
                                more={more()}
                                open={open()}
                                decided={decided()}
                                whose={(d) => dreamWhose(d, agents())}
                                startedBy={(d) => dreamStartedBy(d, agents())}
                                when={dreamWhen}
                                onToggle={(id) => setOpen(open() === id ? null : id)}
                                onState={(id, state) => setDecided((m) => ({ ...m, [id]: state }))}
                                onLoad={(cursor) => load(cursor)}
                            />
                        </>
                    )}
                </DreamsGroup>
                <DreamsOtherGroups groups={groups} pane={props.pane} />
            </PaneScroll>
        </PaneBody>
    );
}

DreamsManager.displayName = "DreamsManager";
