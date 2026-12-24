// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a trigger's kind reads as, and carries for an icon, wherever it appears: the When-to-run
// tiles and the editor's kind choices alike (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md
// §3.1, §4.3). A timer kind's label comes from its kind; an event's from its source. A kind or
// source this build does not know shows as it is named, with a neutral dot.

import { t } from "@/app/i18n/i18n";
import type { DroneTrigger } from "@/types/rpc/DroneTrigger";

/** The event sources a trigger can wait for: an app event, a file change, a local webhook, a poll, an expectation. */
export const EVENT_SOURCES = ["app_event", "file_watch", "webhook_local", "poll", "expect"] as const;

/**
 * A trigger added in the builder carries a client-only id until the drone is saved and srv assigns
 * the real one. The prefix marks it as not srv's, so tiles can tell it apart, look it up uniquely,
 * and the save can send "" in its place.
 */
export const UNSAVED_TRIGGER_PREFIX = "new:";

/** Whether a trigger exists only in the draft so far: srv has no row for it, so jobs.act cannot act on it. */
export function isUnsavedTrigger(trigger: DroneTrigger): boolean {
    return trigger.id === "" || trigger.id.startsWith(UNSAVED_TRIGGER_PREFIX);
}

/** What an event source reads as; a source this build does not know shows as it is named. */
/** Off: paused by someone, or switched off by the scheduler (a one-time trigger that has fired). Only Resume turns it on. */
export const isTriggerOff = (trigger: DroneTrigger): boolean => !trigger.enabled || trigger.paused_reason !== "";

export function eventSourceLabel(source: string): string {
    switch (source) {
        case "app_event":
            return t("drone.trigger.kindAppEvent");
        case "file_watch":
            return t("drone.trigger.kindFileWatch");
        case "webhook_local":
            return t("drone.trigger.kindWebhook");
        case "poll":
            return t("drone.trigger.kindPoll");
        case "expect":
            return t("drone.trigger.kindExpect");
        default:
            return source;
    }
}

/** What a trigger's kind reads as; an event names its source, the rest its kind. */
export function triggerKindLabel(kind: string, source?: string): string {
    switch (kind) {
        case "cron":
            return t("drone.when.kindCron");
        case "every":
            return t("drone.when.kindEvery");
        case "once":
            return t("drone.when.kindOnce");
        case "manual":
            return t("drone.trigger.byHand");
        case "event":
            return source ? eventSourceLabel(source) : t("drone.when.kindEvent");
        // A payload-schema kind from before triggers were stored with the drone.
        case "timer":
            return t("drone.when.kindCron");
        default:
            return kind;
    }
}

/** The icon a trigger's kind carries; an unknown kind gets a neutral dot. */
export function triggerKindIcon(kind: string, source?: string): string {
    switch (kind) {
        case "cron":
        case "timer":
            return "calendar-check";
        case "every":
            return "arrows-rotate";
        case "once":
            return "clock";
        case "manual":
            return "hand";
        case "event":
            switch (source) {
                case "app_event":
                    return "bell";
                case "file_watch":
                    return "eye";
                case "webhook_local":
                    return "link";
                case "poll":
                    return "arrows-rotate";
                case "expect":
                    return "circle-question";
                default:
                    return "circle-dot";
            }
        default:
            return "circle-dot";
    }
}

/**
 * Whether a stored manual trigger does more than the By hand tile already does — srv's own
 * `is_constrained_manual`: a non-default policy, a fire/age limit, a run-on target, or anything
 * carried (outputs, secrets, a template, params). An unconstrained manual trigger is the by-hand
 * run under another name, so the card shows only the one By hand tile for it; a constrained one
 * keeps its own tile, editable like the rest.
 */
export function manualTriggerConstrained(trigger: DroneTrigger): boolean {
    const p = trigger.policy;
    const caps = p.caps;
    return (
        (caps != null && (caps.run_usd != null || caps.day_usd != null || caps.messages_per_day != null)) ||
        trigger.max_fires != null ||
        trigger.max_age_secs != null ||
        trigger.run_on != null ||
        trigger.outputs.length > 0 ||
        trigger.secrets.length > 0 ||
        trigger.template != null ||
        (trigger.params != null && Object.keys(trigger.params).length > 0) ||
        p.timeout_minutes != null ||
        p.max_turns != null ||
        p.retries !== 0 ||
        (p.group != null && p.group !== "") ||
        p.overlap !== "skip" ||
        p.catch_up !== "skip" ||
        !sameResults(p.results) ||
        p.approval !== "none"
    );
}

/** srv's default `policy.results`; a stored plain trigger carries these, so they are not a constraint. */
const DEFAULT_RESULTS = ["ledger", "task_on_failure"];

/** Whether a trigger's results are srv's default set, order aside. */
function sameResults(results: string[] | undefined): boolean {
    const set = new Set(results ?? []);
    return set.size === DEFAULT_RESULTS.length && DEFAULT_RESULTS.every((r) => set.has(r));
}
