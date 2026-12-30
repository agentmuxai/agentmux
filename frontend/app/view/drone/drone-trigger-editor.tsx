// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The When-to-run editor: one trigger of the drone being built, edited inline under its tiles
// (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §4.3). It edits the draft only — the
// builder's Save persists steps and triggers together, and srv assigns a new trigger its id then.
// Fields the editor does not show (a template, its params, outputs, secrets, retries, approval,
// results, and filter keys it does not collect) are carried through from the stored trigger untouched.

import { For, Show, createMemo, createSignal, onCleanup, type JSX } from "solid-js";
import { createStore, type SetStoreFunction } from "solid-js/store";

import { Button, Field, SegmentedControl, TextInput, type SelectOption } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { DroneTrigger } from "@/types/rpc/DroneTrigger";
import type { TriggerCaps } from "@/types/rpc/TriggerCaps";
import type { TriggerPolicy } from "@/types/rpc/TriggerPolicy";
import { useAgentList } from "@/app/view/agent/use-agent-list";
import { describeCron } from "../warden-jobs/jobs-format";
import { EVENT_SOURCES, eventSourceLabel, isTriggerOff, triggerKindLabel } from "./drone-trigger-kind";
import type { DroneViewModel } from "./drone-model";
import { breakable, Whole, WholeSelect } from "./drone-whole";
import { noCostStep, NO_COST_TIMEOUT_MINUTES, type NoCostStep } from "./drone-no-cost";

/** A trigger's editable fields, as text (numbers blank when unset), mirroring the Jobs editor's draft. */
export interface TriggerForm {
    name: string;
    kind: string;
    cron: string;
    tz: string;
    everyMinutes: string;
    /** The stored every interval (seconds) behind `everyMinutes`, or 0: an untouched field keeps it exactly, even off whole minutes. */
    everyStoredSecs: number;
    onceAt: string;
    /** The stored once time (ms) behind `onceAt`, or 0 when there is none: an untouched field keeps it exactly. */
    onceStoredAt: number;
    source: string;
    delay: string;
    maxPerHour: string;
    /** The event filter's own fields, by source; srv requires some of them per source, the rest are optional. */
    filterEvent: string;
    filterPath: string;
    filterGlob: string;
    filterChange: string;
    filterSecretHash: string;
    filterQuery: string;
    filterEveryMinutes: string;
    filterUrl: string;
    filterJob: string;
    filterWithinMinutes: string;
    filterExpectEvery: string;
    overlap: string;
    catchUp: string;
    timeoutMinutes: string;
    group: string;
    runCap: string;
    dayCap: string;
    messagesPerDay: string;
    maxFires: string;
    maxAgeSecs: string;
    runOnHost: string;
    runOnLabel: string;
}

/** The viewer's own time zone, the default for a new cron trigger. */
function localZone(): string {
    try {
        return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
    } catch {
        return "UTC";
    }
}

const pad = (n: number): string => String(n).padStart(2, "0");

/** `ms` as a `datetime-local` value, in the viewer's zone. */
function toLocalInput(ms: number): string {
    const d = new Date(ms);
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

const num = (n: number | null | undefined): string => (n == null ? "" : String(n));

const APP_EVENTS = ["agent.turn_ended", "agent.crashed", "app.started", "peer.online", "peer.offline"];
const FILE_CHANGES = ["created", "modified", "removed"];
const POLL_QUERIES = ["tasks", "jobs", "agents", "lan_peers", "api"];

/** The form for a trigger, or the blanks a new one starts from. */
export function formFromTrigger(trigger: DroneTrigger | null): TriggerForm {
    const p = trigger?.policy;
    const caps = p?.caps ?? undefined;
    const filter = trigger?.filter ?? {};
    const fText = (key: string): string => (typeof filter[key] === "string" ? (filter[key] as string) : "");
    const fNum = (key: string): string => (typeof filter[key] === "number" ? String(filter[key]) : "");
    return {
        name: trigger?.name ?? "",
        kind: trigger?.kind ?? "cron",
        cron: trigger?.cron ?? "0 9 * * 1",
        tz: trigger?.tz ?? localZone(),
        everyMinutes: trigger?.seconds != null ? String(Math.round((trigger.seconds / 60) * 10000) / 10000) : "60",
        everyStoredSecs: trigger?.seconds ?? 0,
        onceAt: trigger?.at != null ? toLocalInput(trigger.at) : "",
        onceStoredAt: trigger?.at ?? 0,
        source: trigger?.source || "app_event",
        delay: trigger && trigger.delay > 0 ? String(trigger.delay) : "",
        maxPerHour: trigger && trigger.max_per_hour > 0 ? String(trigger.max_per_hour) : "",
        filterEvent: fText("event") || APP_EVENTS[0],
        filterPath: fText("path"),
        filterGlob: fText("glob"),
        filterChange: fText("change"),
        filterSecretHash: fText("secret_sha256"),
        filterQuery: fText("query") || POLL_QUERIES[0],
        filterEveryMinutes: fNum("every_minutes"),
        filterUrl: fText("url"),
        filterJob: fText("job"),
        filterWithinMinutes: fNum("within_minutes"),
        filterExpectEvery: fNum("every_minutes"),
        overlap: p?.overlap ?? "skip",
        catchUp: p?.catch_up ?? "skip",
        timeoutMinutes: num(p?.timeout_minutes),
        group: p?.group ?? "",
        runCap: num(caps?.run_usd),
        dayCap: num(caps?.day_usd),
        messagesPerDay: num(caps?.messages_per_day),
        maxFires: num(trigger?.max_fires),
        maxAgeSecs: num(trigger?.max_age_secs),
        runOnHost: trigger?.run_on?.host ?? "",
        runOnLabel: trigger?.run_on?.label ?? "",
    };
}

const wholeNumber = (text: string): number | null => {
    const n = Number(text);
    return text.trim() !== "" && Number.isInteger(n) && n >= 0 ? n : null;
};

/** Parse an optional whole-number field; blank is unset, anything else invalid is an error in words. */
function optionalWhole(text: string, field: string, errors: string[]): number | undefined {
    if (text.trim() === "") return undefined;
    const n = wholeNumber(text);
    if (n == null) errors.push(t("drone.when.errWhole", { field }));
    return n;
}

/** The filter keys srv accepts for a poll query: the common ones plus the query's own. */
function pollAllowedKeys(query: string): string[] {
    const own: Record<string, string[]> = {
        tasks: ["holder", "state", "pr", "limit"],
        jobs: ["job", "limit"],
        api: ["url", "auth", "headers", "items", "id", "limit"],
    };
    return ["query", "every_minutes", "include_existing", ...(own[query] ?? [])];
}

/**
 * An event trigger's filter, collected here (srv requires fields per source, see EventFilterFields).
 * Keys the editor does not collect ride through from the stored filter while the source is unchanged.
 */
function buildEventFilter(form: TriggerForm, base: DroneTrigger | null, errors: string[]): Record<string, unknown> {
    const kept: Record<string, unknown> = base && base.kind === "event" && base.source === form.source ? { ...(base.filter ?? {}) } : {};
    const whole = (text: string, field: string, min: number, max: number): number | undefined => {
        const n = wholeNumber(text);
        if (n == null || n < min || n > max) {
            errors.push(field);
            return undefined;
        }
        return n;
    };
    switch (form.source) {
        case "app_event":
            // Another event carries other fields: its predecessor's keys would fail srv's validation.
            if (form.filterEvent !== kept.event) for (const k of Object.keys(kept)) delete kept[k];
            if (!APP_EVENTS.includes(form.filterEvent) && form.filterEvent !== kept.event) errors.push(t("drone.when.errFilterEvent"));
            if (form.filterEvent) kept.event = form.filterEvent;
            break;
        case "file_watch":
            if (!form.filterPath.trim()) errors.push(t("drone.when.errFilterPath"));
            else kept.path = form.filterPath.trim();
            if (form.filterGlob.trim()) kept.glob = form.filterGlob.trim();
            else delete kept.glob;
            if (form.filterChange) kept.change = form.filterChange;
            else delete kept.change;
            break;
        case "webhook_local":
            if (!/^[0-9a-f]{64}$/.test(form.filterSecretHash.trim())) errors.push(t("drone.when.errFilterSecret"));
            else kept.secret_sha256 = form.filterSecretHash.trim();
            break;
        case "poll": {
            // Another query allows other keys: srv rejects the previous query's leftovers.
            if (form.filterQuery !== kept.query) {
                const allowed = pollAllowedKeys(form.filterQuery);
                for (const k of Object.keys(kept)) if (!allowed.includes(k)) delete kept[k];
            }
            kept.query = form.filterQuery;
            const every = whole(form.filterEveryMinutes, t("drone.when.errFilterPollEvery"), 1, 1440);
            if (every != null) kept.every_minutes = every;
            if (form.filterQuery === "jobs") {
                if (!form.filterJob.trim()) errors.push(t("drone.when.errFilterPollJob"));
                else kept.job = form.filterJob.trim();
            }
            if (form.filterQuery === "api") {
                const url = form.filterUrl.trim();
                if (!url || url.includes("{{") || !/^https:\/\//.test(url)) errors.push(t("drone.when.errFilterPollUrl"));
                else kept.url = url;
                if (every != null && every < 5) errors.push(t("drone.when.errFilterPollApiEvery"));
            }
            break;
        }
        case "expect": {
            if (!form.filterJob.trim()) errors.push(t("drone.when.errFilterJob"));
            else kept.job = form.filterJob.trim();
            const within = whole(form.filterWithinMinutes, t("drone.when.errFilterWithin"), 1, 43200);
            if (within != null) kept.within_minutes = within;
            if (form.filterExpectEvery.trim()) {
                const every = whole(form.filterExpectEvery, t("drone.when.errFilterExpectEvery"), 1, 1440);
                if (every != null) kept.every_minutes = every;
            } else delete kept.every_minutes;
            break;
        }
        default:
            break;
    }
    return kept;
}

/** The trigger the form describes, over the stored one's carried-through fields, with what stops it being kept. */
export function triggerFromForm(form: TriggerForm, base: DroneTrigger | null, droneName: string): { trigger: DroneTrigger; errors: string[] } {
    const errors: string[] = [];
    const kind = form.kind;
    const policy: TriggerPolicy = {
        overlap: form.overlap as TriggerPolicy["overlap"],
        catch_up: form.catchUp as TriggerPolicy["catch_up"],
        timeout_minutes: optionalWhole(form.timeoutMinutes, t("jobs.fields.timeout"), errors) ?? null,
        retries: base?.policy.retries ?? 0,
        max_turns: base?.policy.max_turns ?? null,
        group: form.group.trim() || null,
        approval: base?.policy.approval ?? "none",
        // srv's own default: an explicit [] would store as-is and lose ledger + failure-task recording.
        results: base?.policy.results ?? ["ledger", "task_on_failure"],
    };
    const caps: TriggerCaps = {};
    const dollars = (text: string, key: "run_usd" | "day_usd", field: string) => {
        if (text.trim() === "") return;
        const n = Number(text);
        if (Number.isFinite(n) && n >= 0) caps[key] = n;
        else errors.push(t("drone.when.errDollars", { field }));
    };
    dollars(form.runCap, "run_usd", t("jobs.fields.capRun"));
    dollars(form.dayCap, "day_usd", t("jobs.fields.capDay"));
    const messages = optionalWhole(form.messagesPerDay, t("jobs.fields.messagesPerDay"), errors);
    if (messages != null) caps.messages_per_day = messages;
    if (Object.keys(caps).length > 0) policy.caps = caps;

    let seconds: number | undefined;
    let at: number | undefined;
    let delay = base?.delay ?? 0;
    let maxPerHour = base?.max_per_hour ?? 0;
    if (kind === "every") {
        const minutes = Number(form.everyMinutes);
        if (!(minutes > 0)) errors.push(t("drone.when.errEvery"));
        else seconds = Math.round(minutes * 60) === form.everyStoredSecs ? form.everyStoredSecs : Math.round(minutes * 60);
    } else if (kind === "once") {
        const untouched = form.onceStoredAt > 0 && toLocalInput(form.onceStoredAt) === form.onceAt;
        at = untouched ? form.onceStoredAt : form.onceAt ? new Date(form.onceAt).getTime() : NaN;
        if (!Number.isFinite(at)) errors.push(t("drone.when.errOnce"));
    } else if (kind === "event") {
        delay = optionalWhole(form.delay, t("drone.when.delay"), errors) ?? 0;
        maxPerHour = optionalWhole(form.maxPerHour, t("drone.when.maxPerHour"), errors) ?? 0;
    }
    const filter = kind === "event" ? buildEventFilter(form, base, errors) : base?.filter;
    if (kind === "cron" && !form.cron.trim()) errors.push(t("drone.when.errCron"));

    const host = form.runOnHost.trim();
    const label = form.runOnLabel.trim();
    if (host && label) errors.push(t("drone.when.errRunOn"));
    const name = form.name.trim() || [droneName.trim(), triggerKindLabel(kind, form.source)].filter(Boolean).join(" · ") || t("drone.view.untitled");
    const trigger: DroneTrigger = {
        id: base?.id ?? "",
        name,
        enabled: base?.enabled ?? true,
        paused_reason: base?.paused_reason ?? "",
        kind,
        cron: kind === "cron" ? form.cron.trim() : "",
        tz: kind === "cron" ? form.tz.trim() || "UTC" : "",
        seconds,
        at,
        source: kind === "event" ? form.source : "",
        filter,
        delay,
        max_per_hour: maxPerHour,
        policy,
        max_fires: optionalWhole(form.maxFires, t("drone.when.maxFires"), errors),
        max_age_secs: optionalWhole(form.maxAgeSecs, t("drone.when.maxAgeSecs"), errors),
        run_on: host ? { host } : label ? { label } : undefined,
        owner: base?.owner ?? "",
        created_by: base?.created_by ?? "",
        created_by_uid: base?.created_by_uid ?? "",
        last_written_by: base?.last_written_by ?? "",
        template: base?.template,
        params: base?.params,
        outputs: base?.outputs ?? [],
        secrets: base?.secrets ?? [],
    };
    return { trigger, errors };
}

interface FormProps {
    form: TriggerForm;
    set: SetStoreFunction<TriggerForm>;
}

// A box keeps its heading beside it, so a filled one still says what it is: its placeholder is an example value, or ""
// (without one, a compact Field would make the heading the ghost text, gone once the box is filled).
const numField = (props: FormProps, key: keyof TriggerForm, label: string) => (
    <Field label={label} layout="compact">
        <TextInput type="number" min="0" value={props.form[key] as string} onInput={(e) => props.set(key, e.currentTarget.value)} placeholder="" />
    </Field>
);

/** When it runs: the kind, and the fields that kind reads. `off`: the trigger being edited will not start by itself. */
export function WhenFields(props: FormProps & { off: boolean }): JSX.Element {
    const kinds = (): SelectOption[] => [
        { value: "cron", label: t("drone.when.kindCron") },
        { value: "every", label: t("drone.when.kindEvery") },
        { value: "once", label: t("drone.when.kindOnce") },
        { value: "manual", label: t("drone.trigger.byHand") },
        { value: "event", label: t("drone.when.kindEvent") },
    ];
    return (
        <>
            <Field label={t("drone.when.runsLabel")} layout="compact">
                <SegmentedControl options={kinds()} value={props.form.kind} onChange={(v) => props.set("kind", v)} />
            </Field>
            <Show when={props.form.kind === "cron"}>
                <div class="drone-when-grid">
                    <Field
                        label={t("jobs.fields.cron")}
                        layout="compact"
                        hint={props.form.cron.trim() ? breakable(describeCron(props.form.cron, props.form.tz || "UTC")) : undefined}
                        description={t("jobs.fields.cronHelp")}
                    >
                        <TextInput value={props.form.cron} onInput={(e) => props.set("cron", e.currentTarget.value)} spellcheck={false} placeholder="" />
                    </Field>
                    <Field label={t("jobs.fields.timeZone")} layout="compact" description={t("jobs.fields.timeZoneHelp")}>
                        <TextInput value={props.form.tz} onInput={(e) => props.set("tz", e.currentTarget.value)} spellcheck={false} placeholder="" />
                    </Field>
                </div>
            </Show>
            <Show when={props.form.kind === "every"}>
                <Field label={t("jobs.fields.everyMinutes")} layout="compact" description={t("drone.when.everyHelp")}>
                    <TextInput type="number" min="1" value={props.form.everyMinutes} onInput={(e) => props.set("everyMinutes", e.currentTarget.value)} placeholder="" />
                </Field>
            </Show>
            <Show when={props.form.kind === "once"}>
                <Field label={t("jobs.fields.at")} layout="compact" description={t("jobs.fields.atHelp")}>
                    <TextInput type="datetime-local" value={props.form.onceAt} onInput={(e) => props.set("onceAt", e.currentTarget.value)} placeholder="" />
                    {/* A very narrow date box shows the day and cuts the time off. */}
                    <Whole text={props.form.onceAt.replace("T", " ")} />
                </Field>
                <Show when={props.off && new Date(props.form.onceAt).getTime() > Date.now()}>
                    <p class="drone-trigger-note">{t("drone.when.offUntilResume")}</p>
                </Show>
            </Show>
            <Show when={props.form.kind === "event"}>
                <div class="drone-when-grid">
                    <Field label={t("drone.when.source")} layout="compact">
                        <WholeSelect
                            value={props.form.source}
                            onChange={(v) => props.set("source", v)}
                            options={[
                                ...EVENT_SOURCES.map((s) => ({ value: s, label: eventSourceLabel(s) })),
                                // A source this build does not know stays chosen, as it is named.
                                ...(!EVENT_SOURCES.includes(props.form.source as (typeof EVENT_SOURCES)[number]) ? [{ value: props.form.source, label: props.form.source }] : []),
                            ]}
                        />
                    </Field>
                    {numField(props, "delay", `${t("drone.when.delay")} (${t("drone.when.minutes")})`)}
                    {numField(props, "maxPerHour", t("drone.when.maxPerHour"))}
                </div>
                <EventFilterFields form={props.form} set={props.set} />
            </Show>
        </>
    );
}

/** The fields srv requires in an event trigger's filter, by source (its per-source validators name them). */
function EventFilterFields(props: FormProps): JSX.Element {
    const text = (key: keyof TriggerForm, label: string, help?: string) => (
        <Field label={label} layout="compact" description={help}>
            <TextInput value={props.form[key] as string} onInput={(e) => props.set(key, e.currentTarget.value)} spellcheck={false} placeholder="" />
        </Field>
    );
    return (
        <>
            <Show when={props.form.source === "app_event"}>
                <Field label={t("drone.when.filterEvent")} layout="compact">
                    <WholeSelect
                        value={props.form.filterEvent}
                        onChange={(v) => props.set("filterEvent", v)}
                        options={[
                            ...APP_EVENTS.map((e) => ({ value: e, label: e })),
                            ...(!APP_EVENTS.includes(props.form.filterEvent) && props.form.filterEvent ? [{ value: props.form.filterEvent, label: props.form.filterEvent }] : []),
                        ]}
                    />
                </Field>
            </Show>
            <Show when={props.form.source === "file_watch"}>
                <div class="drone-when-grid">
                    {text("filterPath", t("drone.when.filterPath"), t("drone.when.filterPathHelp"))}
                    {text("filterGlob", t("drone.when.filterGlob"))}
                    <Field label={t("drone.when.filterChange")} layout="compact">
                        <WholeSelect
                            value={props.form.filterChange}
                            onChange={(v) => props.set("filterChange", v)}
                            options={[
                                { value: "", label: "" },
                                { value: "created", label: t("drone.when.changeCreated") },
                                { value: "modified", label: t("drone.when.changeModified") },
                                { value: "removed", label: t("drone.when.changeRemoved") },
                                ...(!FILE_CHANGES.includes(props.form.filterChange) && props.form.filterChange ? [{ value: props.form.filterChange, label: props.form.filterChange }] : []),
                            ]}
                        />
                    </Field>
                </div>
            </Show>
            <Show when={props.form.source === "webhook_local"}>{text("filterSecretHash", t("drone.when.filterSecret"), t("drone.when.filterSecretHelp"))}</Show>
            <Show when={props.form.source === "poll"}>
                <div class="drone-when-grid">
                    <Field label={t("drone.when.filterQuery")} layout="compact">
                        <WholeSelect
                            value={props.form.filterQuery}
                            onChange={(v) => props.set("filterQuery", v)}
                            options={[...POLL_QUERIES.map((q) => ({ value: q, label: q })), ...(!POLL_QUERIES.includes(props.form.filterQuery) && props.form.filterQuery ? [{ value: props.form.filterQuery, label: props.form.filterQuery }] : [])]}
                        />
                    </Field>
                    {numField(props, "filterEveryMinutes", t("drone.when.filterEvery"))}
                    <Show when={props.form.filterQuery === "jobs"}>{text("filterJob", t("drone.when.filterJob"))}</Show>
                    <Show when={props.form.filterQuery === "api"}>{text("filterUrl", t("drone.when.filterUrl"))}</Show>
                </div>
            </Show>
            <Show when={props.form.source === "expect"}>
                <div class="drone-when-grid">
                    {text("filterJob", t("drone.when.filterJob"))}
                    {numField(props, "filterWithinMinutes", t("drone.when.filterWithin"))}
                    {numField(props, "filterExpectEvery", t("drone.when.filterExpectEvery"))}
                </div>
            </Show>
        </>
    );
}

/** How a run behaves: overlap, missed runs, timeout, group, caps, limits, and where it runs. */
function PolicyFields(props: FormProps): JSX.Element {
    return (
        <>
            <div class="drone-when-grid">
                <Field label={t("jobs.fields.overlap")} layout="compact">
                    <WholeSelect
                        value={props.form.overlap}
                        onChange={(v) => props.set("overlap", v)}
                        options={[
                            { value: "skip", label: t("drone.when.overlapSkip") },
                            { value: "buffer_one", label: t("drone.when.overlapBufferOne") },
                            { value: "cancel_other", label: t("drone.when.overlapCancelOther") },
                        ]}
                    />
                </Field>
                <Field label={t("jobs.fields.catchUp")} layout="compact" description={t("jobs.fields.catchUpHelp")}>
                    <WholeSelect
                        value={props.form.catchUp}
                        onChange={(v) => props.set("catchUp", v)}
                        options={[
                            { value: "skip", label: t("drone.when.catchUpSkip") },
                            { value: "latest", label: t("drone.when.catchUpLatest") },
                        ]}
                    />
                </Field>
                {numField(props, "timeoutMinutes", t("jobs.fields.timeout"))}
                <Field label={t("jobs.fields.group")} layout="compact" description={t("jobs.fields.groupHelp")}>
                    <TextInput value={props.form.group} onInput={(e) => props.set("group", e.currentTarget.value)} spellcheck={false} placeholder="" />
                </Field>
                <Field label={t("jobs.fields.capRun")} layout="compact">
                    <TextInput type="number" min="0" step="any" value={props.form.runCap} onInput={(e) => props.set("runCap", e.currentTarget.value)} placeholder="" />
                </Field>
                <Field label={t("jobs.fields.capDay")} layout="compact">
                    <TextInput type="number" min="0" step="any" value={props.form.dayCap} onInput={(e) => props.set("dayCap", e.currentTarget.value)} placeholder="" />
                </Field>
                {numField(props, "messagesPerDay", t("jobs.fields.messagesPerDay"))}
                {numField(props, "maxFires", t("drone.when.maxFires"))}
                {numField(props, "maxAgeSecs", `${t("drone.when.maxAgeSecs")} (${t("drone.when.seconds")})`)}
                <Field label={t("drone.when.runOnHost")} layout="compact" description={t("drone.when.runOnHelp")}>
                    <TextInput value={props.form.runOnHost} onInput={(e) => props.set("runOnHost", e.currentTarget.value)} spellcheck={false} placeholder={t("drone.when.runOnNone")} />
                    <Whole example text={props.form.runOnHost ? undefined : t("drone.when.runOnNone")} />
                </Field>
                <Field label={t("drone.when.runOnLabel")} layout="compact">
                    <TextInput value={props.form.runOnLabel} onInput={(e) => props.set("runOnLabel", e.currentTarget.value)} spellcheck={false} placeholder={t("drone.when.runOnLabelExample")} />
                    <Whole example text={props.form.runOnLabel ? undefined : t("drone.when.runOnLabelExample")} />
                </Field>
            </div>
        </>
    );
}

/** One trigger's editor, inline under the tiles: Save keeps it in the draft; srv persists it with the drone. */
export function TriggerEditor(props: { model: DroneViewModel; trigger: DroneTrigger | null; onClose: () => void }): JSX.Element {
    const m = props.model;
    const [form, setForm] = createStore<TriggerForm>(formFromTrigger(props.trigger));
    const [errors, setErrors] = createSignal<string[]>([]);
    const asOpened = JSON.stringify(formFromTrigger(props.trigger));
    // Read from the draft by id: Pause and Resume change it while the editor is open.
    const off = () => {
        const now = m.triggersAtom().find((other) => other.id === props.trigger?.id);
        return now != null && isTriggerOff(now);
    };
    // reactive-coverage: one-shot the list is read when the editor opens and again on every `agents:changed`, by the shared agent list
    const [agents] = useAgentList();
    const noCost = createMemo(() => noCostStep(m.draftAtom().graph, agents() ?? []));
    const noCostLine = (step: NoCostStep): string => {
        const named = { agent: step.agent, provider: step.provider };
        return step.timeoutLimitsIt ? t("drone.when.noCostTimeout", { ...named, minutes: String(NO_COST_TIMEOUT_MINUTES) }) : t("drone.when.noCost", named);
    };
    const save = (): boolean => {
        // A pause or resume may have landed since the form opened: the draft's is kept, not the form's.
        const now = m.triggersAtom().find((trigger) => trigger.id === props.trigger?.id);
        const base = props.trigger && now ? { ...props.trigger, enabled: now.enabled, paused_reason: now.paused_reason } : props.trigger;
        const built = triggerFromForm(form, base, m.draftAtom().name);
        if (built.errors.length > 0) {
            setErrors(built.errors);
            return false;
        }
        // Where the timeout is what limits the spending, a trigger is not saved without one (job_caps::apply_rules).
        if (noCost()?.timeoutLimitsIt) built.trigger.policy.timeout_minutes ??= NO_COST_TIMEOUT_MINUTES;
        m.upsertTrigger(built.trigger);
        props.onClose();
        return true;
    };
    onCleanup(m.watchTriggerForm({ edited: () => JSON.stringify(form) !== asOpened, commit: save }));
    return (
        <div class="drone-when-editor">
            <Field label={t("drone.when.name")} layout="compact">
                <TextInput value={form.name} onInput={(e) => setForm("name", e.currentTarget.value)} spellcheck={false} placeholder={m.draftAtom().name} />
            </Field>
            <WhenFields form={form} set={setForm} off={off()} />
            <PolicyFields form={form} set={setForm} />
            <Show when={noCost()}>{(step) => <p class="drone-trigger-note">{noCostLine(step())}</p>}</Show>
            <p class="drone-trigger-note">{t("drone.when.draftHint")}</p>
            <Show when={errors().length > 0}>
                <ul class="drone-when-errors">
                    <For each={errors()}>{(e) => <li>{e}</li>}</For>
                </ul>
            </Show>
            <div class="drone-when-actions">
                <Button tone="accent" onClick={save}>
                    {t("drone.when.save")}
                </Button>
                <Button tone="quiet" onClick={() => props.onClose()}>
                    {t("drone.when.cancel")}
                </Button>
            </div>
        </div>
    );
}
