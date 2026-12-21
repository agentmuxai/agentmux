// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The When-to-run editor: one trigger of the drone being built, edited inline under its tiles
// (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §4.3). It edits the draft only — the
// builder's Save persists steps and triggers together, and srv assigns a new trigger its id then.
// Fields the editor does not show (a template, its params, outputs, secrets, an event's filter,
// retries, approval, results) are carried through from the stored trigger untouched.

import { For, Show, createSignal, type JSX } from "solid-js";
import { createStore, type SetStoreFunction } from "solid-js/store";

import { Button, Field, SegmentedControl, Select, TextInput, type SelectOption } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { DroneTrigger } from "@/types/rpc/DroneTrigger";
import type { TriggerCaps } from "@/types/rpc/TriggerCaps";
import type { TriggerPolicy } from "@/types/rpc/TriggerPolicy";
import { describeCron } from "../warden-jobs/jobs-format";
import { EVENT_SOURCES, eventSourceLabel, triggerKindLabel } from "./drone-trigger-kind";
import type { DroneViewModel } from "./drone-model";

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

const OVERLAPS = ["skip", "buffer_one", "cancel_other"];
const CATCH_UPS = ["skip", "latest"];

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

/** The form for a trigger, or the blanks a new one starts from. */
export function formFromTrigger(trigger: DroneTrigger | null): TriggerForm {
    const p = trigger?.policy;
    const caps = p?.caps ?? undefined;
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
        results: base?.policy.results ?? [],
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
    if (kind === "cron" && !form.cron.trim()) errors.push(t("drone.when.errCron"));

    const host = form.runOnHost.trim();
    const label = form.runOnLabel.trim();
    if (host && label) errors.push(t("drone.when.errRunOn"));
    const name = form.name.trim() || [droneName.trim(), triggerKindLabel(kind, form.source)].filter(Boolean).join(" · ") || "Drone";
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
        filter: base?.filter,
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

const numField = (props: FormProps, key: keyof TriggerForm, label: string) => (
    <Field label={label} layout="compact">
        <TextInput type="number" min="0" value={props.form[key] as string} onInput={(e) => props.set(key, e.currentTarget.value)} />
    </Field>
);

/** When it runs: the kind, and the fields that kind reads. */
function WhenFields(props: FormProps): JSX.Element {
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
                        hint={props.form.cron.trim() ? describeCron(props.form.cron, props.form.tz || "UTC") : undefined}
                        description={t("jobs.fields.cronHelp")}
                    >
                        <TextInput value={props.form.cron} onInput={(e) => props.set("cron", e.currentTarget.value)} spellcheck={false} />
                    </Field>
                    <Field label={t("jobs.fields.timeZone")} layout="compact" description={t("jobs.fields.timeZoneHelp")}>
                        <TextInput value={props.form.tz} onInput={(e) => props.set("tz", e.currentTarget.value)} spellcheck={false} />
                    </Field>
                </div>
            </Show>
            <Show when={props.form.kind === "every"}>
                <Field label={t("jobs.fields.everyMinutes")} layout="compact" description={t("drone.when.everyHelp")}>
                    <TextInput type="number" min="1" value={props.form.everyMinutes} onInput={(e) => props.set("everyMinutes", e.currentTarget.value)} />
                </Field>
            </Show>
            <Show when={props.form.kind === "once"}>
                <Field label={t("jobs.fields.at")} layout="compact" description={t("jobs.fields.atHelp")}>
                    <TextInput type="datetime-local" value={props.form.onceAt} onInput={(e) => props.set("onceAt", e.currentTarget.value)} />
                </Field>
            </Show>
            <Show when={props.form.kind === "event"}>
                <div class="drone-when-grid">
                    <Field label={t("drone.when.source")} layout="compact">
                        <Select
                            value={props.form.source}
                            onChange={(v) => props.set("source", v)}
                            options={[
                                ...EVENT_SOURCES.map((s) => ({ value: s, label: eventSourceLabel(s) })),
                                // A source this build does not know stays chosen, as it is named.
                                ...(!EVENT_SOURCES.includes(props.form.source as (typeof EVENT_SOURCES)[number]) ? [{ value: props.form.source, label: props.form.source }] : []),
                            ]}
                        />
                    </Field>
                    {numField(props, "delay", `${t("drone.when.delay")} (${t("drone.when.seconds")})`)}
                    {numField(props, "maxPerHour", t("drone.when.maxPerHour"))}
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
                    <Select value={props.form.overlap} onChange={(v) => props.set("overlap", v)} options={OVERLAPS.map((o) => ({ value: o, label: o.replace("_", " ") }))} />
                </Field>
                <Field label={t("jobs.fields.catchUp")} layout="compact" description={t("jobs.fields.catchUpHelp")}>
                    <Select value={props.form.catchUp} onChange={(v) => props.set("catchUp", v)} options={CATCH_UPS.map((o) => ({ value: o, label: o }))} />
                </Field>
                {numField(props, "timeoutMinutes", t("jobs.fields.timeout"))}
                <Field label={t("jobs.fields.group")} layout="compact" description={t("jobs.fields.groupHelp")}>
                    <TextInput value={props.form.group} onInput={(e) => props.set("group", e.currentTarget.value)} spellcheck={false} />
                </Field>
                <Field label={t("jobs.fields.capRun")} layout="compact">
                    <TextInput type="number" min="0" step="any" value={props.form.runCap} onInput={(e) => props.set("runCap", e.currentTarget.value)} />
                </Field>
                <Field label={t("jobs.fields.capDay")} layout="compact">
                    <TextInput type="number" min="0" step="any" value={props.form.dayCap} onInput={(e) => props.set("dayCap", e.currentTarget.value)} />
                </Field>
                {numField(props, "messagesPerDay", t("jobs.fields.messagesPerDay"))}
                {numField(props, "maxFires", t("drone.when.maxFires"))}
                {numField(props, "maxAgeSecs", `${t("drone.when.maxAgeSecs")} (${t("drone.when.seconds")})`)}
                <Field label={t("drone.when.runOnHost")} layout="compact" description={t("drone.when.runOnHelp")}>
                    <TextInput value={props.form.runOnHost} onInput={(e) => props.set("runOnHost", e.currentTarget.value)} spellcheck={false} placeholder={t("drone.when.runOnNone")} />
                </Field>
                <Field label={t("drone.when.runOnLabel")} layout="compact">
                    <TextInput value={props.form.runOnLabel} onInput={(e) => props.set("runOnLabel", e.currentTarget.value)} spellcheck={false} placeholder="os:linux" />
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
    const save = () => {
        const built = triggerFromForm(form, props.trigger, m.draftAtom().name);
        if (built.errors.length > 0) {
            setErrors(built.errors);
            return;
        }
        m.upsertTrigger(built.trigger);
        props.onClose();
    };
    return (
        <div class="drone-when-editor">
            <Field label={t("drone.when.name")} layout="compact">
                <TextInput value={form.name} onInput={(e) => setForm("name", e.currentTarget.value)} spellcheck={false} placeholder={m.draftAtom().name} />
            </Field>
            <WhenFields form={form} set={setForm} />
            <PolicyFields form={form} set={setForm} />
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
