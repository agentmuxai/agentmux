// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Epics view (docs/specs/SPEC_KANBAN_EPICS_2026_12_31.md): each epic with how its tasks stand, New epic,
// and the line above the columns while one epic's tasks are shown.

import { createMemo, createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";

import { Button, SegmentedControl, Select, TextArea, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { registerRecycleBlocker } from "@/app/store/recycle-blockers";
import { holdUnsaved } from "@/app/view/editor/unsaved-holders";

import { agentsByRecentUse } from "./kanban-agent-order";
import { AgentChip } from "./kanban-card";
import { agentLabel } from "./kanban-columns";
import { epicLine, sectionOf, type EpicSection, type KanbanViewName } from "./kanban-epics";
import type { KanbanSectionState } from "./kanban-section-state";
import { Field } from "@/app/element/ui/Field";
import { agentColor } from "./kanban-colors";
import type { KanbanEpic, KanbanTask } from "./kanban-types";

import "./kanban-epics.scss";

type Part = { s: KanbanSectionState };

/** Every board's tasks: an epic's can be on any. */
const tasksById = (s: KanbanSectionState) => new Map((s.model.everything()?.tasks ?? []).map((task) => [task.id, task]));

/** Tasks or Epics. Absent until srv has answered for epics, so an older srv shows no switch. */
export function ViewSwitch(props: Part): JSX.Element {
    const s = props.s;
    const byId = createMemo(() => tasksById(s));
    const waiting = () => (s.epics.epics() ?? []).filter((e) => sectionOf(e, byId()) === "waits").length;
    return (
        <Show when={s.epics.epics() || s.epics.error() || s.view() === "epics"}>
            <SegmentedControl<KanbanViewName>
                density="compact"
                ariaLabel={t("kanban.epics.view")}
                value={s.view()}
                onChange={s.setView}
                options={[
                    { value: "tasks", label: t("kanban.epics.tasks") },
                    {
                        value: "epics",
                        label: waiting() > 0 ? t("kanban.epics.epicsWaiting", { count: waiting() }) : t("kanban.epics.epics"),
                    },
                ]}
            />
        </Show>
    );
}

export function NewEpic(props: Part & { onDone: () => void }): JSX.Element {
    const s = props.s;
    const [name, setName] = createSignal("");
    const [goal, setGoal] = createSignal("");
    const [doneWhen, setDoneWhen] = createSignal("");
    const [owner, setOwner] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    const typed = () => (name() + goal() + doneWhen()).trim();
    onCleanup(registerRecycleBlocker(() => (typed() ? "a new epic is typed but not added" : null)));

    const submit = async (e: Event) => {
        e.preventDefault();
        if (!name().trim() || busy()) return;
        setBusy(true);
        const res = await s.model.act({
            action: "epic_create",
            title: name().trim(),
            payload: goal().trim() || undefined,
            agent: owner() || undefined,
            // An epic's points are sentences only: none is a check AgentMux reads.
            done_when: doneWhen().trim() ? doneWhen().split("\n").map((line) => line.trim()).filter(Boolean) : undefined,
        });
        setBusy(false);
        if (!res) return;
        s.epics.reload();
        props.onDone();
    };

    return (
        <form ref={holdUnsaved(() => (typed() ? t("kanban.epics.unsaved") : null))} class="kanban-new" onSubmit={(e) => void submit(e)}>
            <Field layout="compact" label={t("kanban.epics.namePlaceholder")}>
                <TextInput density="compact" value={name()} onInput={(e) => setName(e.currentTarget.value)} autofocus />
            </Field>
            <Field layout="compact" label={t("kanban.epics.goalPlaceholder")}>
                <TextArea
                    variant="plain"
                    class="kanban-drawer__text"
                    rows={2}
                    value={goal()}
                    onInput={(e) => setGoal(e.currentTarget.value)}
                />
            </Field>
            <Field layout="compact" label={t("kanban.epics.donePlaceholder")}>
                <TextArea
                    variant="plain"
                    class="kanban-drawer__text"
                    rows={3}
                    value={doneWhen()}
                    onInput={(e) => setDoneWhen(e.currentTarget.value)}
                />
            </Field>
            <div class="kanban-drawer__row kanban-epics__add">
                <Field layout="compact" label={t("kanban.epics.owner")}>
                    <Select
                        density="compact"
                        value={owner()}
                        onChange={setOwner}
                        options={[
                            { value: "", label: t("kanban.epics.noOwner") },
                            ...agentsByRecentUse(s.agents()).map((a) => ({ value: a.name, label: agentLabel(a) })),
                        ]}
                    />
                </Field>
                <Button type="submit" density="compact" tone="accent" icon="plus" busy={busy()} disabled={!name().trim()}>
                    {t("kanban.epics.add")}
                </Button>
                <Button density="compact" tone="quiet" onClick={props.onDone}>
                    {t("kanbanBoard.newTask.cancel")}
                </Button>
            </div>
        </form>
    );
}

function Bar(props: { epic: KanbanEpic }): JSX.Element {
    const total = () => props.epic.done + props.epic.doing + props.epic.todo;
    const share = (n: number) => `${total() ? (n / total()) * 100 : 0}%`;
    return (
        <div class="kanban-epic__progress">
            {/* An epic with no task yet has no progress to show; its line says so. */}
            <Show when={total() > 0}>
                {/* The numbers below say the same in words. */}
                <div class="kanban-epic__bar" aria-hidden="true">
                    {/* An empty part would still take the gap beside it. */}
                    <Show when={props.epic.done > 0}>
                        <span class="kanban-epic__bar-done" style={{ width: share(props.epic.done) }} />
                    </Show>
                    <Show when={props.epic.doing > 0}>
                        <span class="kanban-epic__bar-doing" style={{ width: share(props.epic.doing) }} />
                    </Show>
                </div>
                <div class="kanban-epic__counts">
                    {t("kanban.epics.done", { done: props.epic.done, total: total() })}
                    <Show when={props.epic.doing > 0}>{` · ${t("kanban.epics.doing", { count: props.epic.doing })}`}</Show>
                </div>
            </Show>
        </div>
    );
}

function Line(props: { epic: KanbanEpic; byId: ReadonlyMap<string, KanbanTask> }): JSX.Element {
    const line = createMemo(() => epicLine(props.epic, props.byId));
    const words = () => {
        const l = line();
        switch (l.kind) {
            case "waits":
                return t("kanban.epics.waits", { text: l.text });
            case "stopped":
                return t("kanban.epics.stopped", { reason: l.reason, title: l.text });
            case "done":
                return t("kanban.epics.allDone");
            case "next":
                return t("kanban.epics.next", { text: l.text });
            default:
                return t("kanban.epics.noTasks");
        }
    };
    const wanted = () => line().kind === "waits" || line().kind === "stopped";
    return (
        <div class="kanban-epic__line" classList={{ "kanban-epic__line--waits": wanted() }}>
            <Show when={wanted()}>
                <i class="fa-solid fa-circle-exclamation" aria-hidden="true" />
            </Show>
            <span>{words()}</span>
        </div>
    );
}

function EpicCard(props: Part & { epic: KanbanEpic; byId: ReadonlyMap<string, KanbanTask> }): JSX.Element {
    const s = props.s;
    const e = () => props.epic;
    const owner = () => s.agents().find((a) => (e().owner_uid && a.uid === e().owner_uid) || a.name === e().owner);
    const open = () => s.pickEpic(e().num);
    const colors = () => {
        const { owner_uid: uid, owner_color: color } = e();
        return uid && color ? { ...s.agentColors(), [uid]: color } : s.agentColors();
    };
    // The strip at the left is the owner's colour, and the accent with no owner (kanban-epics.scss).
    const edge = () => agentColor(owner(), e().owner_uid || undefined, colors(), "identity");
    return (
        <div
            class="kanban-epic"
            style={{ "--kanban-epic-edge": edge() }}
            role="button"
            tabIndex={0}
            data-epic={e().epic_ref}
            onClick={open}
            onKeyDown={(ev) => {
                if (ev.key !== "Enter" && ev.key !== " ") return;
                ev.preventDefault();
                open();
            }}
        >
            <div class="kanban-epic__about">
                <div class="kanban-epic__name">{e().name}</div>
                <Show when={e().done_when.length > 0} fallback={<div class="kanban-epic__dim">{e().goal}</div>}>
                    <div class="kanban-epic__dim">{t("kanban.epics.doneWhen", { points: e().done_when.join(", ") })}</div>
                </Show>
                <div class="kanban-epic__who">
                    <Show when={e().owner}>
                        <AgentChip name={e().owner} uid={e().owner_uid || undefined} agent={owner()} colors={colors()} plain />
                    </Show>
                    <Show when={e().added_recently > 0}>
                        <span class="kanban-epic__dim">{t("kanban.epics.added", { count: e().added_recently })}</span>
                    </Show>
                </div>
            </div>
            <Bar epic={e()} />
            <Line epic={e()} byId={props.byId} />
        </div>
    );
}

const SECTIONS: readonly EpicSection[] = ["waits", "going", "new"];

function sectionName(section: EpicSection): string {
    switch (section) {
        case "waits":
            return t("kanban.epics.sectionWaits");
        case "going":
            return t("kanban.epics.sectionGoing");
        default:
            return t("kanban.epics.sectionNew");
    }
}

/** The Epics view's toolbar and what went wrong. */
export function EpicsHead(props: Part): JSX.Element {
    const s = props.s;
    return (
        <>
            <div class="kanban-toolbar">
                <ViewSwitch s={s} />
                <span class="kanban-epics__space" />
                <Button density="compact" tone="accent" icon="plus" onClick={() => s.setAddingEpic(true)}>
                    {t("kanban.epics.new")}
                </Button>
            </div>
            <Show when={s.epics.error()}>
                {(e) => (
                    <div class="warden-manager-error kanban-error" role="alert">
                        {e()}
                    </div>
                )}
            </Show>
            <Show when={s.model.error() ?? s.model.loadError()}>
                {(e) => (
                    <div class="warden-manager-error kanban-error" role="alert">
                        {e()}
                    </div>
                )}
            </Show>
        </>
    );
}

export function EpicsList(props: Part): JSX.Element {
    const s = props.s;
    // Closed epics have no place yet: nothing closes one before the next slice.
    const open = () => (s.epics.epics() ?? []).filter((e) => e.state === "open");
    const byId = createMemo(() => tasksById(s));
    let list!: HTMLDivElement;
    onMount(() => (list.scrollTop = s.listAt.top));
    return (
            <div ref={list} class="kanban-epics" onScroll={(e) => (s.listAt.top = e.currentTarget.scrollTop)}>
                {/* Only a read that answered may say there are none. */}
                <Show when={s.epics.epics() && !s.epics.error() && open().length === 0}>
                    <p class="warden-manager-dim">{t("kanban.epics.none")}</p>
                </Show>
                <For each={SECTIONS}>
                    {(section) => {
                        const here = () => open().filter((e) => sectionOf(e, byId()) === section);
                        return (
                            <Show when={here().length > 0}>
                                <section class={`kanban-epics__section kanban-epics__section--${section}`} aria-label={sectionName(section)}>
                                    <h3 class="kanban-epics__head">
                                        {sectionName(section)} <span>{here().length}</span>
                                    </h3>
                                    {/* Keyed by number, so a card stays mounted when the epics are read again. */}
                                    <For each={here().map((e) => e.num)}>
                                        {(num) => (
                                            <Show when={here().find((e) => e.num === num)}>
                                                {(epic) => <EpicCard s={s} epic={epic()} byId={byId()} />}
                                            </Show>
                                        )}
                                    </For>
                                </section>
                            </Show>
                        );
                    }}
                </For>
            </div>
    );
}

/** Above the columns while one epic's tasks are shown: the way back, and what the epic is for. */
export function PickedEpicBar(props: Part): JSX.Element {
    const s = props.s;
    // Finished over a week ago, cancelled or on an archived board: in no list, but the epic still holds it.
    const missing = createMemo(() => {
        const all = s.model.everything();
        const epic = s.pickedEpic();
        if (!all || !epic) return 0;
        const have = new Set(all.tasks.map((task) => task.id));
        return epic.task_ids.filter((id) => !have.has(id)).length;
    });
    return (
        <Show when={s.pickedEpic()}>
            {(e) => (
                <div class="kanban-epics__picked">
                    <Button
                        density="compact"
                        tone="quiet"
                        icon="arrow-left"
                        onClick={() => s.pickEpic(null)}
                    >
                        {t("kanban.epics.all")}
                    </Button>
                    <span class="kanban-epics__picked-name">{e().name}</span>
                    <Show when={e().done_when.length > 0}>
                        <span class="kanban-epic__dim">{t("kanban.epics.doneWhen", { points: e().done_when.join(", ") })}</span>
                    </Show>
                    <Show when={missing() > 0}>
                        <span class="kanban-epic__dim">{t("kanban.epics.notShown", { count: missing() })}</span>
                    </Show>
                </div>
            )}
        </Show>
    );
}
