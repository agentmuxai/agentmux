// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's initiatives, in its Fleet card: the lasting aims the Supervisor reminds it of when one has slipped. The
 * panel lists them with who set each and what the last look found, and adds, changes, pauses, resumes and ends them.
 * docs/specs/SPEC_SWARM_SUPERVISOR_INITIATIVES_2026_12_24.md I5.
 */

import { createEffect, createMemo, createSignal, For, on, Show, type JSX } from "solid-js";
import { Button, CloseButton, ConfirmPanel, Field, TextArea, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { settingsAtom } from "@/app/store/global";
import { supervisorEnabled, supervisorOffByPerson } from "@/app/store/supervisor";
import { tip } from "@/app/element/tip";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { SupervisorInitiative } from "@/types/rpc/SupervisorInitiative";
import type { SupervisorInitiatives } from "@/types/rpc/SupervisorInitiatives";

const ACTIVE_MAX = 3;

const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
// Kept together, so a narrow pane does not break a date in two.
const day = (ms: number) => new Date(ms).toLocaleDateString([], { day: "numeric", month: "short" }).replace(/ /g, "\u00a0");
/** A time of today by the clock; one of another day with its date. */
const when = (ms: number) => (new Date(ms).toDateString() === new Date().toDateString() ? clock(ms) : `${day(ms)} ${clock(ms)}`);

const addedBy = (i: SupervisorInitiative) => {
    const date = day(i.set_at_ms);
    if (i.set_by === "person") return t("swarm.initiatives.setByYou", { date });
    if (i.set_by === "lead") return t("swarm.initiatives.setByLead", { name: i.set_by_name, date });
    return t("swarm.initiatives.setBySelf", { date });
};

/** Who added it, and who else has reworded it, as the person reads it. */
export function initiativeSetBy(i: SupervisorInitiative): string {
    if (!i.changed_by) return addedBy(i);
    const by = i.changed_by === "person" ? "changedByYou" : i.changed_by === "lead" ? "changedByLead" : "changedBySelf";
    return `${addedBy(i)}, ${t(`swarm.initiatives.${by}`)}`;
}

/** Where it stands: paused, reminders stopped, or what the last look found. */
export function initiativeStanding(i: SupervisorInitiative): string {
    if (i.state === "paused") return t("swarm.initiatives.paused");
    if (i.reminders_paused) return t("swarm.initiatives.remindersStopped");
    if (!i.finding) return t("swarm.initiatives.notLooked");
    if (i.finding === "on_course") return t("swarm.initiatives.onCourse", { time: when(i.finding_at_ms) });
    if (i.finding === "unknown") return t("swarm.initiatives.unknown", { time: when(i.finding_at_ms) });
    if (i.reminded_at_ms > 0 && i.reminded_at_ms >= i.finding_at_ms) return t("swarm.initiatives.reminded", { time: when(i.reminded_at_ms) });
    return t("swarm.initiatives.slipped", { time: when(i.finding_at_ms) });
}

/** srv's words for the day's cap (`PAUSED_DAY` in `watcher/initiatives.rs`). */
const DAY_CAP = "24 looks today";
const DAY_MS = 24 * 60 * 60_000;

/** The line that says why there are no looks. The day's count starts again at midnight UTC, said in the person's time. */
export function looksPausedLine(why: string): string {
    if (why !== DAY_CAP) return t("swarm.initiatives.looksPaused", { why });
    return t("swarm.initiatives.looksPausedDay", { time: clock((Math.floor(Date.now() / DAY_MS) + 1) * DAY_MS) });
}

/** A date field's value for a time, in the person's zone, and the end of that day for a value. */
const dateValue = (ms: number) => {
    if (!ms) return "";
    const d = new Date(ms);
    const two = (n: number) => String(n).padStart(2, "0");
    return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
};
const endOfDay = (value: string) => (value ? new Date(`${value}T23:59:59`).getTime() : 0);

type Words = { name: string; aim: string; signs: string; until_ms: number };
type Sent = Omit<Parameters<typeof RpcApi.SupervisorSaveInitiativeCommand>[1], "block_id">;

function Editor(props: { from?: SupervisorInitiative; onSave: (words: Words) => Promise<string | null>; onCancel: () => void }): JSX.Element {
    const [name, setName] = createSignal(props.from?.name ?? "");
    const [aim, setAim] = createSignal(props.from?.aim ?? "");
    const [signs, setSigns] = createSignal(props.from?.signs ?? "");
    const was = { until_ms: props.from?.until_ms ?? 0 };
    const [until, setUntil] = createSignal(dateValue(was.until_ms));
    const [busy, setBusy] = createSignal(false);
    const [refused, setRefused] = createSignal<string | null>(null);
    // An end time an agent set is not at the end of its day: an untouched date keeps it as it is.
    const untouched = () => until() === dateValue(was.until_ms);
    const past = () => !untouched() && until() !== "" && until() < dateValue(Date.now());
    const ready = () => name().trim() !== "" && aim().trim() !== "" && !past();
    // Rewording another's makes it the person's to hold.
    const takesOver = () => !!props.from && props.from.set_by !== "person" && props.from.changed_by !== "person";
    const save = async (e: Event) => {
        e.preventDefault();
        if (!ready() || busy()) return;
        setBusy(true);
        try {
            setRefused(await props.onSave({ name: name(), aim: aim(), signs: signs(), until_ms: untouched() ? was.until_ms : endOfDay(until()) }));
        } finally {
            setBusy(false);
        }
    };
    return (
        <form class="swarm-initiative-editor" onSubmit={(e) => void save(e)}>
            <Field layout="compact" label={t("swarm.initiatives.name")}>
                <TextInput autofocus maxLength={60} value={name()} onInput={(e) => setName(e.currentTarget.value)} />
            </Field>
            <Field layout="compact" label={t("swarm.initiatives.aim")} description={t("swarm.initiatives.aimHelp")}>
                <TextArea rows={2} maxLength={300} value={aim()} onInput={(e) => setAim(e.currentTarget.value)} />
            </Field>
            <Field layout="compact" label={t("swarm.initiatives.signs")} description={t("swarm.initiatives.signsHelp")}>
                <TextArea rows={2} maxLength={300} value={signs()} onInput={(e) => setSigns(e.currentTarget.value)} />
            </Field>
            <Field layout="compact" label={t("swarm.initiatives.until")}>
                {/* A date box shows no ghost text: the empty placeholder keeps its heading beside it. */}
                <TextInput type="date" placeholder="" min={dateValue(Date.now())} value={until()} onInput={(e) => setUntil(e.currentTarget.value)} />
            </Field>
            <Show when={takesOver()}>
                <div class="swarm-initiatives-note">{t("swarm.initiatives.takeOver")}</div>
            </Show>
            <Show when={past() ? t("swarm.initiatives.pastDate") : refused()}>
                {(why) => (
                    <div class="swarm-initiatives-error" role="alert">
                        {why()}
                    </div>
                )}
            </Show>
            <div class="swarm-initiative-actions">
                <Button density="compact" onClick={() => props.onCancel()}>
                    {t("swarm.initiatives.cancel")}
                </Button>
                <Button density="compact" tone="accent" type="submit" busy={busy()} disabled={!ready()}>
                    {t("swarm.initiatives.save")}
                </Button>
            </div>
        </form>
    );
}

/** One initiative: who set it, where it stands, and what can be done with it. Ending one asks first, under its row. */
function Row(props: { initiative: SupervisorInitiative; send: (change: Sent) => Promise<boolean>; onEdit: () => void }): JSX.Element {
    const [ending, setEnding] = createSignal(false);
    const i = () => props.initiative;
    const paused = () => i().state === "paused";
    return (
        <>
            <div class="swarm-initiative" data-state={i().state}>
                <span class="swarm-initiative-name">{i().name}</span>
                <span class="swarm-initiative-by">{initiativeSetBy(i())}</span>
                <span class="swarm-initiative-standing" data-finding={i().finding}>
                    {initiativeStanding(i())}
                </span>
                <Show when={!paused() && i().finding === "slipped" && i().finding_why}>
                    <span class="swarm-initiative-why">{i().finding_why}</span>
                </Show>
                <span class="swarm-initiative-aim" {...tip(i().aim)}>
                    {i().aim}
                </span>
                <Show when={i().until_ms}>
                    <span class="swarm-initiative-by">{t("swarm.initiatives.untilDate", { date: day(i().until_ms) })}</span>
                </Show>
                <span class="swarm-initiative-buttons">
                    <Button density="compact" onClick={() => props.send({ id: i().id, state: paused() ? "active" : "paused" })}>
                        {t(paused() ? "swarm.initiatives.resume" : "swarm.initiatives.pause")}
                    </Button>
                    <Button density="compact" onClick={() => props.onEdit()}>
                        {t("swarm.initiatives.edit")}
                    </Button>
                    <Button density="compact" onClick={() => setEnding(true)}>
                        {t("swarm.initiatives.end")}
                    </Button>
                </span>
            </div>
            <Show when={ending()}>
                <ConfirmPanel
                    title={t("swarm.initiatives.endTitle", { name: i().name })}
                    confirmLabel={t("swarm.initiatives.endConfirm")}
                    cancelLabel={t("swarm.initiatives.cancel")}
                    destructive
                    onConfirm={async () => {
                        if (await props.send({ id: i().id, state: "ended" })) setEnding(false);
                    }}
                    onCancel={() => setEnding(false)}
                >
                    {t("swarm.initiatives.endBody")}
                </ConfirmPanel>
            </Show>
        </>
    );
}

/** The agent's initiatives as srv has them, read again when the pane's summary of them moves, and the changes sent. */
function useInitiatives(pane: { blockId: string; meta: Record<string, unknown> | undefined }) {
    const [list, setList] = createSignal<SupervisorInitiatives | null>(null);
    /** Why the last change was refused; a list read in the background says nothing about it. */
    const [error, setError] = createSignal<string | null>(null);
    const [unread, setUnread] = createSignal<string | null>(null);
    // Without the code srv starts its reasons with.
    const words = (e: unknown) => (e instanceof Error ? e.message : String(e)).replace(/^[A-Z][A-Z_]+: /, "");
    const load = async () => {
        try {
            setList(await RpcApi.SupervisorInitiativesCommand(TabRpcClient, { block_id: pane.blockId }));
            setUnread(null);
        } catch (e) {
            setUnread(words(e));
        }
    };
    // srv writes a summary to the pane when a look or a change moves something: the list is read again then, and not
    // for the rest of the pane's meta, which changes all the time.
    const moved = createMemo(() => `${pane.blockId} ${JSON.stringify(pane.meta?.["supervisor:aims"] ?? null)}`);
    createEffect(on(moved, () => void load()));

    /** Send a change; why it was refused, or null when it was taken. */
    const attempt = async (change: Sent) => {
        try {
            setList(await RpcApi.SupervisorSaveInitiativeCommand(TabRpcClient, { block_id: pane.blockId, ...change }));
            setError(null);
            return null;
        } catch (e) {
            return words(e);
        }
    };
    /** A change from a row, whose refusal is said at the top; whether it was taken. */
    const send = async (change: Sent) => {
        const why = await attempt(change);
        if (why !== null) setError(why);
        return why === null;
    };
    return { list, attempt, send, why: () => error() ?? unread() };
}

export function InitiativesPanel(props: {
    blockId: string;
    meta: Record<string, unknown> | undefined;
    onClose: () => void;
}): JSX.Element {
    const { list, attempt, send, why } = useInitiatives(props);
    /** The initiative being edited, "new" for one being added, null for neither. */
    const [editing, setEditing] = createSignal<string | null>(null);

    /** The form says its own refusal, beside Save. */
    const save = async (id: string | undefined, w: Words) => {
        const why = await attempt({ id, ...w });
        if (why === null) setEditing(null);
        return why;
    };

    const items = () => list()?.initiatives ?? [];
    // A row is kept by its id, so an open edit or question outlives a list read again.
    const ids = createMemo(() => items().map((i) => i.id));
    const full = () => items().filter((i) => i.state === "active").length >= ACTIVE_MAX;

    // Why nothing will look at these, when nothing will.
    const silent = () => {
        if (!supervisorEnabled(settingsAtom())) return t("swarm.initiatives.offAll");
        return supervisorOffByPerson(props.meta) ? t("swarm.initiatives.offHere") : null;
    };

    return (
        <div
            class="swarm-initiatives"
            role="group"
            aria-label={t("swarm.initiatives.title")}
            onKeyDown={(e) => {
                if (e.key !== "Escape") return;
                e.stopPropagation();
                if (editing()) setEditing(null);
                else props.onClose();
            }}
        >
            <div class="swarm-initiatives-head">
                <span class="swarm-initiatives-title">{t("swarm.initiatives.title")}</span>
                <CloseButton size="sm" onClick={() => props.onClose()} />
            </div>
            <Show when={why()}>
                {(why) => (
                    <div class="swarm-initiatives-error" role="alert">
                        {why()}
                    </div>
                )}
            </Show>
            <Show when={silent()}>{(why) => <div class="swarm-initiatives-note">{why()}</div>}</Show>
            <Show when={list()?.paused}>
                {(why) => <div class="swarm-initiatives-note">{looksPausedLine(why())}</div>}
            </Show>
            <Show when={list() && items().length === 0 && editing() !== "new"}>
                <div class="swarm-initiatives-note">{t("swarm.initiatives.none")}</div>
            </Show>
            <For each={ids()}>
                {(id) => {
                    // The last known one while the row is on its way out.
                    const i = createMemo<SupervisorInitiative>((was) => items().find((one) => one.id === id) ?? was!);
                    return (
                        <div class="swarm-initiative-item">
                            <Show when={editing() !== id} fallback={<Editor from={i()} onSave={(w) => save(id, w)} onCancel={() => setEditing(null)} />}>
                                <Row initiative={i()} send={send} onEdit={() => setEditing(id)} />
                            </Show>
                        </div>
                    );
                }}
            </For>
            <Show when={full()}>
                <div class="swarm-initiatives-note">{t("swarm.initiatives.full")}</div>
            </Show>
            <Show
                when={editing() === "new"}
                fallback={
                    <Button density="compact" icon="plus" disabled={full()} onClick={() => setEditing("new")}>
                        {t("swarm.initiatives.add")}
                    </Button>
                }
            >
                <Editor onSave={(w) => save(undefined, w)} onCancel={() => setEditing(null)} />
            </Show>
        </div>
    );
}
