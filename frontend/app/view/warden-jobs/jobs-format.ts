// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Words for the Jobs section (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §3.3): a cron
// expression in words, a run's badge, a job's state, a cost. Whether a run failed is srv's call
// (`failed`, §3.4); this only says it.

import type { PillTone } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { DroppedEvents } from "@/types/rpc/DroppedEvents";
import type { JobRunRow } from "@/types/rpc/JobRunRow";
import type { JobView } from "@/types/rpc/JobView";

// Standard cron numbering, as srv reads it (backend/cron/expr.rs): 0 and 7 are Sunday, 1 is Monday.
const DAY_KEYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
const DAY_NAMES = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

/** A day-of-week field with its names (`MON`, `mon-fri`) as standard numbers. */
function dowNumbers(dow: string): string {
    return dow.replace(/[a-z]{3}/gi, (name) => {
        const i = DAY_NAMES.indexOf(name.toUpperCase());
        return i < 0 ? name : String(i);
    });
}

const two = (n: number) => String(n).padStart(2, "0");
const isNum = (s: string) => /^\d+$/.test(s);

/** A 5-field cron expression, read in `zone`, in words for the common shapes ("every 15 min", "daily
 *  06:00 UTC", "Mondays 06:00 UTC"); anything else stays the expression. */
export function describeCron(expression: string, zone: string = "UTC"): string {
    const f = expression.trim().split(/\s+/);
    if (f.length !== 5) return expression;
    const [min, hour, dom, mon] = f;
    const dow = dowNumbers(f[4]);
    const anyDay = dom === "*" && mon === "*";
    if (anyDay && dow === "*" && hour === "*") {
        if (min === "*") return t("jobsFormat.cron.everyMinute");
        const every = /^\*\/(\d+)$/.exec(min);
        if (every) return t("jobs.approval.triggerEvery", { n: every[1] });
        if (isNum(min)) return t("jobsFormat.cron.hourly", { min: two(Number(min)) });
    }
    if (anyDay && dow === "*" && isNum(min)) {
        const every = /^\*\/(\d+)$/.exec(hour);
        if (every) return t("jobsFormat.cron.everyHourAt", { n: every[1], min: two(Number(min)) });
    }
    if (!isNum(min) || !isNum(hour)) return expression;
    const time = `${two(Number(hour))}:${two(Number(min))} ${zone}`;
    if (anyDay && dow === "*") return t("jobsFormat.cron.daily", { time });
    if (anyDay && dow === "1-5") return t("jobsFormat.cron.weekdays", { time });
    if (anyDay && /^\d(,\d)*$/.test(dow) && dow.split(",").every((d) => Number(d) <= 7)) {
        const days = dow.split(",").map((d) => t(`jobsFormat.day.${DAY_KEYS[Number(d) % 7]}`));
        return `${days.join(", ")} ${time}`;
    }
    if (mon === "*" && dow === "*" && isNum(dom)) return t("jobsFormat.cron.monthly", { day: String(Number(dom)), time });
    return expression;
}

/** A job's trigger in words: its cron expression in its zone, "every 2 h", "once, <date>", "by hand". */
export function describeTrigger(job: Pick<JobView, "source" | "trigger_kind" | "expression" | "tz" | "every_secs" | "once_at_ms">): string {
    if (job.source === "drone") return t("jobs.approval.triggerHand");
    // A cloud job without a schedule starts when its reporter says so.
    if (job.source === "cloud" && job.trigger_kind === "manual") return t("jobsFormat.whenItReports");
    switch (job.trigger_kind) {
        case "every": {
            const s = job.every_secs ?? 0;
            if (s % 3600 === 0 && s >= 3600) return t("jobsFormat.everyHours", { n: String(s / 3600) });
            return s % 60 === 0 ? t("jobs.approval.triggerEvery", { n: String(s / 60) }) : t("jobsFormat.everySec", { n: String(s) });
        }
        case "once":
            return job.once_at_ms != null
                ? t("jobsFormat.onceAt", { when: new Date(job.once_at_ms).toLocaleString() })
                : t("jobs.approval.triggerOnce");
        case "manual":
            return t("jobs.approval.triggerHand");
        default:
            return describeCron(job.expression, job.tz || "UTC");
    }
}

/** What a job does in words (§3.2): Messages {agent}, Files a task, Starts a worker or Runs {drone}. A cloud job's
 *  Cloud mark and reporter line say it, so it has no sentence of its own. */
export function describeAction(job: Pick<JobView, "action">): string {
    const { kind, name } = job.action;
    switch (kind) {
        case "message":
            return t("jobs.manager.action.message", { name });
        case "task":
            return t("jobs.manager.action.task");
        case "spawn":
            return t("jobs.manager.action.spawn");
        case "drone":
            return t("jobs.manager.action.drone", { name });
        default:
            return "";
    }
}

/** "in 3 h", "in 12 min", "in 40 s", or "now" for a time just reached. */
export function inWords(thenMs: number, nowMs: number): string {
    const s = Math.round((thenMs - nowMs) / 1000);
    if (s <= 0) return t("tower.history.now");
    if (s < 60) return t("jobsFormat.in.seconds", { n: String(s) });
    const m = Math.round(s / 60);
    if (m < 120) return t("jobsFormat.in.minutes", { n: String(m) });
    const h = Math.round(m / 60);
    return h < 48 ? t("jobsFormat.in.hours", { n: String(h) }) : t("jobsFormat.in.days", { n: String(Math.round(h / 24)) });
}

/** Why a run was skipped, missed or stopped, in a few words (§3.1 `reason`). */
const REASON_KEYS: Record<string, string> = {
    paused: "swarm.supervisor.action.paused",
    paused_all: "jobsFormat.reason.pauseAll",
    app_not_running: "jobsFormat.reason.appOff",
    computer_asleep: "jobsFormat.reason.asleep",
    target_missing: "swarm.cron.noTarget",
    target_stopped: "swarm.cron.notRunning",
    held: "drone.runs.waitingForAgent",
    stopped: "jobsFormat.reason.stopped",
    drone_changed: "jobsFormat.reason.droneChanged",
    superseded: "jobsFormat.reason.superseded",
    passed_on: "jobsFormat.reason.passedOn",
    expired: "jobsFormat.reason.expired",
    overlap: "jobsFormat.reason.overlap",
    group_busy: "jobsFormat.reason.groupBusy",
    delay_wait: "jobsFormat.reason.delayWait",
    max_fires: "jobsFormat.reason.maxRuns",
    rate: "jobsFormat.reason.rate",
    job_cap: "jobsFormat.reason.jobCap",
    account_cap: "jobsFormat.reason.accountCap",
    message_cap: "jobsFormat.reason.messageCap",
    run_cap: "jobsFormat.reason.runCap",
    timeout: "ambientPurposes.timedOut",
    no_report: "jobsFormat.reason.noReport",
    not_started: "jobsFormat.reason.notStarted",
};

export function reasonText(reason: string): string {
    return Object.hasOwn(REASON_KEYS, reason) ? t(REASON_KEYS[reason]) : reason;
}

/** An infrastructure status that isn't `ok`, in words (§3.1 `infra`). */
const INFRA_KEYS: Record<string, string> = {
    error: "jobsFormat.infra.error",
    timeout: "ambientPurposes.timedOut",
    over_budget: "jobsFormat.infra.overBudget",
    interrupted: "jobsFormat.infra.interrupted",
};

interface RunBadge {
    label: string;
    tone: PillTone;
    /** Longer words for the tooltip. */
    detail: string;
    /** A skip: hollow in the strip. */
    hollow: boolean;
}

/** A run's badge: the outcome (ok, findings, failed, unknown) once it ran, else what kept it from
 *  running (missed, skipped, waiting, running). Red only when srv says it failed (§3.4). */
export function runBadge(run: JobRunRow): RunBadge {
    const why = run.reason ? reasonText(run.reason) : "";
    const withWhy = (s: string) => (why ? `${s}: ${why}` : s);
    switch (run.state) {
        case "skipped": {
            const skips = run.skip_count > 1 ? ` (×${run.skip_count})` : "";
            const label = t("jobsFormat.run.skipped");
            return { label, tone: "neutral", detail: withWhy(label) + skips, hollow: true };
        }
        case "scheduled":
            return plain("jobsFormat.run.starting", "neutral");
        case "running":
            return plain("swarm.background.running", "accent");
        case "missed":
        case "lost": {
            if (onPurpose(run)) return endedOnPurpose(run, why);
            const label = t(run.state === "missed" ? "jobsFormat.run.missed" : "jobsFormat.run.lost");
            return { label, tone: "error", detail: withWhy(label), hollow: false };
        }
        case "pending":
            return pendingBadge(run, withWhy);
    }
    return finishedBadge(run);
}

/** A badge whose tooltip says what the badge says. */
function plain(key: string, tone: PillTone): RunBadge {
    return { label: t(key), tone, detail: t(key), hollow: false };
}

/** A run still to start, or one that never did. */
function pendingBadge(run: JobRunRow, withWhy: (s: string) => string): RunBadge {
    if (run.failed) {
        const label = t("jobsFormat.run.missed");
        return { label, tone: "error", detail: withWhy(label), hollow: false };
    }
    if (run.ended_at_ms != null && run.reason === "passed_on") {
        const label = t("jobsFormat.run.passedOn");
        return { label, tone: "neutral", detail: withWhy(label), hollow: false };
    }
    if (run.ended_at_ms != null) {
        return { label: t("jobsFormat.run.replaced"), tone: "neutral", detail: withWhy(t("jobsFormat.run.notRun")), hollow: true };
    }
    return { label: t("drone.landing.run.waiting"), tone: "neutral", detail: withWhy(t("jobsFormat.run.waitingForAgent")), hollow: false };
}

/** Stopped or replaced, and srv says that is no failure. */
function onPurpose(run: JobRunRow): boolean {
    return !run.failed && (run.reason === "stopped" || run.reason === "overlap");
}

function endedOnPurpose(run: JobRunRow, why: string): RunBadge {
    if (run.reason === "overlap") {
        return { label: t("jobsFormat.run.replaced"), tone: "neutral", detail: t("jobsFormat.run.replacedByNext"), hollow: false };
    }
    const label = t("jobsFormat.run.stopped");
    return { label, tone: "neutral", detail: `${label}: ${why}`, hollow: false };
}

/** A run that ran: its infrastructure status when that went wrong, else what it reported. */
function finishedBadge(run: JobRunRow): RunBadge {
    const cut = run.infra === "interrupted" && onPurpose(run);
    const status = run.infra && run.infra !== "ok" && !cut ? run.infra : "";
    const infra = status && Object.hasOwn(INFRA_KEYS, status) ? t(INFRA_KEYS[status]) : status;
    const failed = t("drone.landing.run.failed");
    if (infra) return { label: failed, tone: "error", detail: t("jobsFormat.run.failedWith", { why: infra }), hollow: false };
    switch (run.outcome) {
        case "ok":
            return { label: t("jobsFormat.run.ok"), tone: "ok", detail: t("jobsFormat.run.ok"), hollow: false };
        case "findings":
            return { label: t("jobsFormat.run.findings"), tone: "warn", detail: t("jobsFormat.run.withFindings"), hollow: false };
        case "failed":
            return { label: failed, tone: "error", detail: t("jobsFormat.run.reportedFailed"), hollow: false };
        default:
            if (cut) return endedOnPurpose(run, reasonText(run.reason));
            return {
                label: t("accountsTab.unknown"),
                tone: run.failed ? "error" : "neutral",
                detail: t("jobsFormat.run.noWord"),
                hollow: false,
            };
    }
}

/** A job's state in words (§3.3 "State"). */
export function stateText(state: JobView["state"]): { label: string; tone: PillTone } {
    switch (state) {
        case "paused":
            return { label: t("swarm.state.paused"), tone: "warn" };
        case "paused_all":
            return { label: t("jobsFormat.state.pausedAll"), tone: "warn" };
        case "ended":
            return { label: t("jobsFormat.state.ended"), tone: "neutral" };
        default:
            return { label: t("swarm.state.active"), tone: "ok" };
    }
}

/** "$0.42", or "—" when no run reported a cost. */
export function costText(usd: number, known: boolean): string {
    if (!known) return "—";
    return `$${usd < 10 ? usd.toFixed(2) : usd.toFixed(0)}`;
}

/** How many jobs are failing: the title's "Jobs · N failing" (§3.3). */
export function failingCount(jobs: readonly JobView[] | null | undefined): number {
    return (jobs ?? []).filter((j) => j.failing).length;
}

/** Cloud events srv refused since it started, in words, or `""` when none were. */
export function droppedText(dropped: readonly DroppedEvents[] | null | undefined): string {
    const shown = (dropped ?? []).filter((d) => d.count > 0);
    const total = shown.reduce((n, d) => n + d.count, 0);
    if (total === 0) return "";
    const parts = shown.map((d) => `${d.count} ${d.reason}`);
    return t("jobsFormat.dropped", { count: total, parts: parts.join(", ") });
}

/** The Kanban task a failed run went to (`links.kanban_task`, §3.4), if srv linked one. */
export function kanbanTask(run: JobRunRow): { id: string; num: number } | null {
    const task = (run.links as { kanban_task?: { id?: unknown; num?: unknown } }).kanban_task;
    return typeof task?.num === "number" && typeof task.id === "string" ? { id: task.id, num: task.num } : null;
}
