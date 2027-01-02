// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Drone pane's Runs section: what ran, across every drone — the next-run strip on top, the
// unified history below it, and a run's detail with its steps. Pause all lives here; cloud rows
// carry their Cloud mark and their reporter's Run now link instead of a drone link.

import { For, Show, createEffect, createMemo, createSignal, onCleanup, type JSX } from "solid-js";

import { Button, Field, Pill, SegmentedControl, Select, type PillTone } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { makeIconClass } from "@/util/util";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { serverCapIs } from "@/app/store/server-caps";
import type { DroneBlockState } from "@/types/rpc/DroneBlockState";
import type { NextRunEntry } from "@/types/rpc/NextRunEntry";
import type { RunRow } from "@/types/rpc/RunRow";
import type { DroneViewModel } from "./drone-model";
import { DroneRunsModel } from "./drone-runs-model";
import { DroneRunAnswer } from "./drone-run-answer";
import { openLink } from "@/app/store/global";
import { revealBlock } from "@/app/util/reveal-block";
import { openDestination } from "@/app/deeplinks/open";
import { triggerKindIcon, triggerKindLabel } from "./drone-trigger-kind";
import { ArtPicture, OutcomeGlyph } from "@/app/view/art/ArtGlyph";
import { costText, droppedText, inWords, reasonText } from "../warden-jobs/jobs-format";
import { CloudReporters } from "../warden-jobs/cloud-reporters";

import "./drone-runs.scss";

const RESULT_LABELS: Record<string, () => string> = {
    all: () => t("drone.runs.resultAll"),
    failing: () => t("drone.runs.resultFailing"),
    running: () => t("drone.runs.resultRunning"),
    done: () => t("drone.runs.resultDone"),
    failed: () => t("drone.runs.resultFailed"),
    cancelled: () => t("drone.runs.resultCancelled"),
    stopped: () => t("drone.runs.resultStopped"),
    replaced: () => t("drone.runs.resultReplaced"),
    waiting: () => t("drone.runs.resultWaiting"),
    needs_attention: () => t("drone.runs.resultNeedsAttention"),
    skipped: () => t("drone.runs.resultSkipped"),
    missed: () => t("drone.runs.resultMissed"),
    pending: () => t("drone.runs.resultPending"),
    lost: () => t("drone.runs.resultLost"),
    passed_on: () => t("drone.runs.resultPassedOn"),
};

const RESULT_TONES: Record<string, PillTone> = {
    done: "ok",
    failed: "error",
    missed: "error",
    running: "accent",
    needs_attention: "warn",
    skipped: "warn",
    lost: "warn",
    cancelled: "neutral",
    stopped: "neutral",
    replaced: "neutral",
    waiting: "neutral",
    pending: "neutral",
    passed_on: "neutral",
};

/** The result's glyph: a run stopped or replaced has the cancelled one. */
function glyphOf(result: string): string {
    return result === "stopped" || result === "replaced" ? "cancelled" : result;
}

/** A step's status as a run result, for its pill's tone; any other status reads as running. */
const STEP_RESULTS: Record<string, string> = { done: "done", error: "failed", skipped: "skipped", waiting: "waiting" };

function fmtDateTime(ms: number): string {
    return new Intl.DateTimeFormat(undefined, { dateStyle: "short", timeStyle: "short" }).format(ms);
}

/** When the run started: one that waited for its agent keeps the first try's time (`started_at_ms` moves to the send). */
function startedAt(row: RunRow): number {
    const waited = (row.links as { waited_since_ms?: unknown } | undefined)?.waited_since_ms;
    return typeof waited === "number" ? waited : row.started_at_ms;
}

function fmtTook(row: RunRow, nowMs: number): string {
    const end = row.ended_at_ms ?? nowMs;
    const secs = Math.max(0, Math.round((end - startedAt(row)) / 1000));
    if (secs < 60) return `${secs}s`;
    const mins = Math.floor(secs / 60);
    if (mins < 60) return `${mins}m ${secs % 60}s`;
    return `${Math.floor(mins / 60)}h ${mins % 60}m`;
}

function startedBy(row: RunRow): string {
    switch (row.source) {
        case "trigger":
            return row.trigger_name || triggerKindLabel(row.trigger);
        case "manual":
            return t("drone.trigger.byHand");
        case "agent":
            return t("drone.runs.startedAgent");
        case "catch_up":
            return t("drone.runs.startedCatchUp");
        case "retry":
            return t("drone.runs.startedRetry");
        case "cloud":
            return t("drone.runs.cloudMark");
        default:
            return row.source;
    }
}

/** The cloud reporters RPCs, in the shape CloudReporters asks for. */
const reporterModel = {
    reporters: () => RpcApi.JobsReportersListCommand(TabRpcClient),
    addReporter: (name: string, publicKey: string) => RpcApi.JobsReportersAddCommand(TabRpcClient, { name, public_key: publicKey }),
    forgetReporter: (name: string) => RpcApi.JobsReportersForgetCommand(TabRpcClient, { name }),
};

function NextStripRow(props: { entry: NextRunEntry; nowMs: number; busy: () => boolean; open: () => Promise<void>; runNow: () => void }): JSX.Element {
    const e = () => props.entry;
    const when = () => (e().next_run_ms != null ? inWords(e().next_run_ms!, props.nowMs) : t("drone.runs.eventTrigger"));
    return (
        <div class="drone-runs-next-row">
            <Button tone="quiet" class="drone-runs-next-main" onClick={() => props.open()} {...tip(e().drone_name)}>
                <i class={makeIconClass(triggerKindIcon(e().trigger_kind), false)} aria-hidden="true" />
                <span class="drone-runs-next-drone">{e().drone_name}</span>
                <span class="drone-runs-next-when">
                    {triggerKindLabel(e().trigger_kind)} · {when()}
                </span>
            </Button>
            <Show when={e().paused}>
                <Pill tone="warn">{e().paused_reason || t("drone.when.paused")}</Pill>
            </Show>
            <Show when={e().running} fallback={<Pill>{t("drone.runs.idle")}</Pill>}>
                <Pill tone="accent">{t("drone.runs.runningNow")}</Pill>
            </Show>
            <Button density="compact" disabled={e().paused || e().running || props.busy()} onClick={() => props.runNow()}>
                {t("drone.when.runNow")}
            </Button>
        </div>
    );
}

function RunHistoryRow(props: { row: RunRow; nowMs: number; selected: boolean; select: () => void }): JSX.Element {
    const row = () => props.row;
    const cloud = () => row().source === "cloud";
    return (
        <Button
            density="compact"
            pressed={props.selected}
            class={`drone-runs-row${props.selected ? " drone-runs-row--selected" : ""}${row().failing ? " drone-runs-row--failing" : ""}`}
            onClick={() => props.select()}
        >
            <span class="drone-runs-cell drone-runs-when">{fmtDateTime(startedAt(row()))}</span>
            <span class="drone-runs-cell drone-runs-drone">
                <Show when={cloud()} fallback={row().drone_gone ? t("drone.runs.droneGone") : row().drone_name}>
                    <Pill icon="cloud">{t("drone.runs.cloudMark")}</Pill> {row().reporter || row().job_name}
                </Show>
            </span>
            <span class="drone-runs-cell drone-runs-started">
                <i class={makeIconClass(triggerKindIcon(row().trigger), false)} aria-hidden="true" /> {startedBy(row())}
            </span>
            <span class="drone-runs-cell drone-runs-took">{fmtTook(row(), props.nowMs)}</span>
            <span class="drone-runs-cell">
                <Pill tone={RESULT_TONES[row().result] ?? "neutral"}>
                    <OutcomeGlyph result={glyphOf(row().result)} animateKey={`run:${row().id}:${row().result}`} />
                    {RESULT_LABELS[row().result]?.() ?? row().result}
                </Pill>
            </span>
            <span class="drone-runs-cell drone-runs-cost">{costText(row().cost_usd, row().cost_known)}</span>
        </Button>
    );
}

function stepText(value: unknown): string {
    if (value == null) return "";
    if (typeof value === "string") return value;
    try {
        return JSON.stringify(value);
    } catch {
        return String(value);
    }
}

/** A reported link: a URL, or `{ label, url }` (srv keeps only https ones). */
function reportedLinks(row: RunRow): { label: string; url: string }[] {
    const reported = (row.links as { reported?: unknown } | undefined)?.reported;
    if (!Array.isArray(reported)) return [];
    return reported
        .flatMap((l) => {
            if (typeof l === "string") return [{ label: l, url: l }];
            if (l && typeof l === "object" && typeof (l as { url?: unknown }).url === "string") {
                const { url, label } = l as { url: string; label?: unknown };
                return [{ label: typeof label === "string" && label ? label : url, url }];
            }
            return [];
        })
        .filter((l) => l.url.startsWith("https://"));
}

/**
 * The run's Kanban task: a `task` job's run carries its bare number, an incident's run `{ id, num }`, with no number
 * for a task on another board (`num` null).
 */
function kanbanTaskOf(row: RunRow): { num: number | null } | null {
    const task = (row.links as { kanban_task?: unknown } | undefined)?.kanban_task;
    if (typeof task === "number") return { num: task };
    const { id, num } = (task ?? {}) as { id?: unknown; num?: unknown };
    return typeof id === "string" ? { num: typeof num === "number" ? num : null } : null;
}

function transcriptBlock(row: RunRow): string | null {
    const transcript = (row.links as { transcript?: { block_id?: unknown } } | undefined)?.transcript;
    return typeof transcript?.block_id === "string" && transcript.block_id ? transcript.block_id : null;
}

/** AgentMux stopped while one of the run's steps was running, and the run asks what to do with it (srv: jobs/answer.rs). */
function waitsForAnswer(row: RunRow): boolean {
    return row.ended_at_ms == null && !!(row.links as { needs_answer?: unknown } | undefined)?.needs_answer;
}

/** Its message isn't sent yet (srv keeps the run `pending`): the agent isn't running and the run tries again, or the
 *  message is held for the agent. */
function waitsForAgent(row: RunRow): boolean {
    return row.result === "pending" && row.ended_at_ms == null && (row.reason === "target_stopped" || row.reason === "held");
}

/** Its message went from the hold after the Drone run had ended, so that run's Message step still says it was held. */
function sentFromHold(row: RunRow): boolean {
    return (row.links as { sent_from_hold?: unknown } | undefined)?.sent_from_hold === true;
}

/** A Message step that ended with its message kept for later (srv: executor/blocks/message.rs): nothing was delivered. */
function heldMessage(output: unknown): boolean {
    const out = output as { delivered?: unknown; held?: unknown } | null | undefined;
    return out?.held === true && out.delivered === false;
}

/** A Message step says delivered once the message reaches the pane. One given back after that (signed out, a usage
 *  limit) was not: the run waits for it again, or ended without it. */
function givenBack(row: RunRow, output: unknown): "waiting" | "unsent" | null {
    const links = row.links as { kept?: unknown } | undefined;
    if ((output as { delivered?: unknown } | null | undefined)?.delivered !== true || !links?.kept) return null;
    if (waitsForAgent(row)) return "waiting";
    // A held run ended by a pause or a withdrawal stays `pending` with an end time.
    const over = row.state === "pending" && row.ended_at_ms != null && row.result !== "passed_on";
    return row.state === "missed" || row.state === "skipped" || over ? "unsent" : null;
}

function tookText(row: RunRow): string {
    if (row.ended_at_ms != null) return fmtTook(row, row.ended_at_ms);
    if (waitsForAnswer(row)) return t("drone.runs.waitingForAnswer");
    return t(waitsForAgent(row) ? "drone.runs.waitingForAgent" : "drone.runs.stillRunning");
}

/** The drone run the person can answer: one that stopped mid-step and has not ended; else null. */
function answerable(row: RunRow): string | null {
    return row.result === "needs_attention" && row.ended_at_ms == null ? row.drone_run_id : null;
}

/** One step of the run, with what its status means for a run whose message was kept for later. */
function RunStep(props: { blockId: string; step: DroneBlockState; row: RunRow }): JSX.Element {
    // The try that found no agent isn't a failed step while the run still waits.
    const unsent = () => props.step.status === "error" && waitsForAgent(props.row);
    const held = () => props.step.status === "done" && heldMessage(props.step.output);
    const back = () => (props.step.status === "done" ? givenBack(props.row, props.step.output) : null);
    const sentLater = () => props.step.status === "error" && sentFromHold(props.row);
    const status = () => {
        if (sentLater()) return "done";
        if (back() === "unsent") return "skipped";
        return unsent() || held() || back() ? "waiting" : props.step.status;
    };
    const text = () => {
        if (sentLater()) return t("drone.runs.sentFromHold");
        if (unsent()) return t(props.row.reason === "held" ? "drone.runs.waitingHeld" : "drone.runs.notSentYet");
        if (held()) return t("drone.runs.heldForAgent");
        if (back()) return t(back() === "waiting" ? "drone.runs.waitingHeld" : "drone.runs.neverSent");
        return props.step.error || stepText(props.step.output);
    };
    return (
        <div class="drone-runs-step">
            <span class="drone-runs-step-id">{props.blockId}</span>
            <Pill tone={RESULT_TONES[STEP_RESULTS[status()] ?? "running"] ?? "neutral"}>
                <OutcomeGlyph result={status()} animateKey={`step:${props.row.id}:${props.blockId}:${status()}`} />
                {held() ? t("drone.runs.stepHeld") : status()}
            </Pill>
            <span class="drone-runs-step-text">{text()}</span>
        </div>
    );
}

/** What is known about the run, and what to do when it waits for an answer. */
function RunFields(props: { row: RunRow }): JSX.Element {
    const row = () => props.row;
    const field = (label: string, value: JSX.Element) => (
        <div class="drone-runs-detail-field">
            <span class="drone-runs-detail-label">{label}</span>
            <span class="drone-runs-detail-value">{value}</span>
        </div>
    );
    return (
        <>
            <div class="drone-runs-detail-grid">
                {field(t("drone.runs.colStartedBy"), startedBy(row()))}
                {field(t("drone.runs.started"), fmtDateTime(startedAt(row())))}
                {row().scheduled_for_ms != null ? field(t("drone.runs.scheduled"), fmtDateTime(row().scheduled_for_ms)) : null}
                {field(t("drone.runs.colTook"), tookText(row()))}
                {row().reason ? field(t("drone.runs.reason"), row().result === "replaced" ? t("jobsFormat.run.replacedByNext") : reasonText(row().reason)) : null}
                {field(t("drone.runs.colCost"), costText(row().cost_usd, row().cost_known))}
                {row().account_id ? field(t("drone.runs.account"), row().account_id) : null}
                {!waitsForAnswer(row()) && !waitsForAgent(row()) && (row().summary || row().outcome) ? field(t("drone.runs.summary"), row().summary || row().outcome) : null}
            </div>
            <Show when={waitsForAnswer(row())}>
                <p class="drone-runs-note">{t("drone.runs.waitingForAnswerHelp")}</p>
            </Show>
        </>
    );
}

function RunDetail(props: { runs: DroneRunsModel; openDrone: (row: RunRow) => Promise<void>; close: () => void }): JSX.Element {
    const row = () => props.runs.selectedRow()!;
    const reported = () => reportedLinks(row());
    const transcript = () => transcriptBlock(row());
    const kanban = () => kanbanTaskOf(row());
    const cloudLink = () => (row().cloud_run_now_link?.startsWith("https://") ? row().cloud_run_now_link : null);
    const steps = () => Object.entries(props.runs.steps()?.block_states ?? {});
    return (
        <section class="drone-runs-detail" aria-label={t("drone.section.runs")}>
            <div class="drone-runs-detail-head">
                <strong>
                    {row().drone_name || t("drone.runs.droneGone")} · {RESULT_LABELS[row().result]?.() ?? row().result}
                </strong>
                <Show when={row().drone_id && row().source !== "cloud"}>
                    <Button density="compact" onClick={() => props.openDrone(row())}>
                        {t("drone.runs.openDrone")}
                    </Button>
                </Show>
                <Button density="compact" tone="quiet" onClick={() => props.close()}>
                    {t("drone.runs.close")}
                </Button>
            </div>
            <RunFields row={row()} />
            <Show keyed when={answerable(row())}>
                {(runId) => <DroneRunAnswer runId={runId} reason={props.runs.steps()?.error} onAnswered={() => void props.runs.refresh()} />}
            </Show>
            <Show when={row().source === "cloud"}>
                <p class="drone-runs-note">
                    <Show when={cloudLink()} fallback={row().cloud_run_now_ask_owner ? `${t("drone.runs.askOwner")} ${row().cloud_run_now_ask_owner}` : null}>
                        {(href) => (
                            <a href={href()} target="_blank" rel="noreferrer">
                                {t("drone.when.runNow")}
                            </a>
                        )}
                    </Show>
                </p>
            </Show>
            <Show when={reported().length > 0 || transcript() || kanban()}>
                <div class="drone-runs-links">
                    <span class="drone-runs-detail-label">{t("drone.runs.links")}</span>{" "}
                    <For each={reported()}>
                        {(l) => (
                            <Button density="compact" tone="quiet" icon="arrow-up-right-from-square" onClick={() => openLink(l.url)} {...tip(l.url)}>
                                {l.label.length > 24 ? `${l.label.slice(0, 23)}…` : l.label}
                            </Button>
                        )}
                    </For>
                    <Show when={transcript()}>
                        {(b) => (
                            <Button density="compact" tone="quiet" icon="message" onClick={() => revealBlock(b(), { source: "runs" })}>
                                {t("drone.runs.transcript")}
                            </Button>
                        )}
                    </Show>
                    <Show when={kanban()}>
                        {(task) => (
                            <Button
                                density="compact"
                                tone="quiet"
                                icon="table-columns"
                                onClick={() => openDestination({ view: "kanban" }, { source: { kind: "person", via: "click" } })}
                            >
                                {task().num === null ? t("drone.runs.kanbanTaskElsewhere") : t("drone.runs.kanbanTask", { num: task().num })}
                            </Button>
                        )}
                    </Show>
                </div>
            </Show>
            <Show when={steps().length > 0}>
                <div class="drone-runs-steps">
                    <span class="drone-runs-detail-label">{t("drone.runs.steps")}</span>
                    <For each={steps()}>{([blockId, st]) => <RunStep blockId={blockId} step={st} row={row()} />}</For>
                </div>
            </Show>
        </section>
    );
}

function NextStrip(props: { runs: DroneRunsModel; openDrone: (droneId: string) => Promise<void> }): JSX.Element {
    const runs = props.runs;
    return (
        <Show when={runs.nextRuns().length > 0}>
            <section class="drone-runs-next" aria-label={t("drone.runs.nextRuns")}>
                <h3 class="drone-runs-next-title">{t("drone.runs.nextRuns")}</h3>
                {/* A cloud workspace that is stopped runs nothing, whatever a countdown says. */}
                <Show when={serverCapIs("update.who", "cloud")}>
                    <p class="drone-runs-note">{t("drone.runs.onlyWhileWorkspaceOn")}</p>
                </Show>
                <For each={runs.nextRuns()}>
                    {(entry) => (
                        <NextStripRow
                            entry={entry}
                            nowMs={runs.nowMs()}
                            busy={() => runs.busyKey() === `run:${entry.trigger_id}`}
                            open={() => props.openDrone(entry.drone_id)}
                            runNow={() => runs.runNow(entry.trigger_id)}
                        />
                    )}
                </For>
            </section>
        </Show>
    );
}

function RunsFilters(props: { runs: DroneRunsModel; droneOptions: { value: string; label: string }[] }): JSX.Element {
    const runs = props.runs;
    return (
        <div class="drone-runs-filters">
            <Field label={t("drone.runs.filterDrone")} layout="compact">
                <Select value={runs.filters().droneId} options={props.droneOptions} onChange={(v) => runs.setFilter({ droneId: v })} />
            </Field>
            <Field label={t("drone.runs.filterSource")} layout="compact">
                <SegmentedControl
                    value={runs.filters().source}
                    options={[
                        { value: "all", label: t("drone.runs.sourceAll") },
                        { value: "triggers", label: t("drone.runs.sourceTriggers") },
                        { value: "manual", label: t("drone.runs.sourceManual") },
                        { value: "cloud", label: t("drone.runs.sourceCloud") },
                    ]}
                    onChange={(v) => runs.setFilter({ source: v })}
                />
            </Field>
            <Field label={t("drone.runs.filterResult")} layout="compact">
                <Select
                    value={runs.filters().result}
                    options={Object.keys(RESULT_LABELS).map((value) => ({ value, label: RESULT_LABELS[value]() }))}
                    onChange={(v) => runs.setFilter({ result: v })}
                />
            </Field>
        </div>
    );
}

/** The history list: its column head, the rows (or the empty picture and line), and the older-runs paging. */
function RunsHistory(props: { runs: DroneRunsModel }): JSX.Element {
    const runs = props.runs;
    return (
        <>
            <div class="drone-runs-list-head" aria-hidden="true">
                <span>{t("drone.runs.colWhen")}</span>
                <span>{t("drone.runs.colDrone")}</span>
                <span>{t("drone.runs.colStartedBy")}</span>
                <span>{t("drone.runs.colTook")}</span>
                <span>{t("drone.runs.colResult")}</span>
                <span>{t("drone.runs.colCost")}</span>
            </div>
            <Show
                when={runs.runs().length > 0}
                fallback={
                    <div class="drone-runs-empty">
                        <ArtPicture />
                        <p class="drone-runs-note">{t("drone.runs.none")}</p>
                    </div>
                }
            >
                <For each={runs.runs()}>
                    {(row) => <RunHistoryRow row={row} nowMs={runs.nowMs()} selected={runs.selectedId() === row.id} select={() => runs.select(row)} />}
                </For>
            </Show>
            <Show when={runs.hasMore()}>
                <div class="drone-runs-older">
                    <Button density="compact" disabled={runs.busyKey() !== ""} onClick={() => runs.loadOlder()}>
                        {t("drone.runs.olderRuns")}
                    </Button>
                </div>
            </Show>
        </>
    );
}

export function DroneRunsSection(props: { model: DroneViewModel }): JSX.Element {
    const m = props.model;
    const runs = new DroneRunsModel((n) => m.setJobsFailing(n));
    const [reportersOpen, setReportersOpen] = createSignal(false);
    createEffect(() => runs.setVisible(m.shown() && m.sectionAtom() === "runs"));
    onCleanup(() => runs.stop());

    // A deep link's run (or older trigger/job id): resolve once, then clear the request.
    let handledRequest = "";
    createEffect(() => {
        const req = m.jobRequest();
        if (!req) {
            handledRequest = "";
            return;
        }
        if (req === handledRequest) return;
        handledRequest = req;
        void runs.resolveRequest(req).finally(() => m.clearJobRequest());
    });

    // The builder's Reset (inside openDrone) clears the active run, so select it only once the drone is open;
    // a run with no drone run id has no step trace to show active there.
    const openDrone = async (droneId: string, runId?: string | null): Promise<void> => {
        m.selectSection("drones");
        if ((await m.openDrone(droneId)) === false) return;
        if (runId) m.selectActiveRun(runId);
    };
    const droneOptions = createMemo(() => {
        const byId = new Map<string, string>();
        for (const n of runs.nextRuns()) byId.set(n.drone_id, n.drone_name);
        for (const r of runs.runs()) if (r.drone_id) byId.set(r.drone_id, r.drone_name);
        return [{ value: "", label: t("drone.runs.filterAllDrones") }, ...[...byId.entries()].map(([value, label]) => ({ value, label: label || value }))];
    });
    const pausedAll = () => runs.pausedAll();
    const dropped = () => droppedText(runs.dropped());

    return (
        <div class="drone-runs-container">
            <div class="drone-runs" style={{ zoom: m.zoom() }}>
                <div class="drone-runs-toolbar">
                    <Button density="compact" disabled={runs.busyKey() === "pause-all"} onClick={() => runs.togglePauseAll()}>
                        {pausedAll() ? t("drone.runs.resumeAllRuns") : t("drone.runs.pauseAllRuns")}
                    </Button>
                    <Button density="compact" onClick={() => setReportersOpen((v) => !v)}>
                        {t("drone.runs.cloudReporters")}
                    </Button>
                </div>
                <Show when={pausedAll()}>
                    {(flag) => (
                        <p class="drone-runs-banner" role="status">
                            {t("drone.runs.pausedAllBanner", { when: fmtDateTime(flag().set_at_ms), by: flag().set_by })}
                        </p>
                    )}
                </Show>
                <Show when={dropped()}>
                    <p class="drone-runs-note">{dropped()}</p>
                </Show>
                <Show when={runs.error()}>
                    <p class="drone-runs-note drone-runs-note-error" role="alert">
                        {runs.error()}
                    </p>
                </Show>
                <Show when={reportersOpen()}>
                    <CloudReporters model={reporterModel} polled={runs.nowMs()} onClose={() => setReportersOpen(false)} />
                </Show>
                <NextStrip runs={runs} openDrone={(id) => openDrone(id)} />
                <RunsFilters runs={runs} droneOptions={droneOptions()} />
                <Show when={runs.selectedRow()}>
                    <RunDetail runs={runs} openDrone={(row) => openDrone(row.drone_id, row.drone_run_id)} close={() => runs.select(null)} />
                </Show>
                <RunsHistory runs={runs} />
            </div>
        </div>
    );
}

DroneRunsSection.displayName = "DroneRunsSection";
