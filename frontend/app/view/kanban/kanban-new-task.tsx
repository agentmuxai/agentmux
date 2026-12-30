// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The operator writes a task down (SPEC_WARDEN_KANBAN_2026_10_20.md §6.4): for an agent or anyone,
// now or on hold.

import { createSignal, onCleanup, type JSX } from "solid-js";

import { Button, Select, Switch, TextArea, TextInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { registerRecycleBlocker } from "@/app/store/recycle-blockers";
import { holdUnsaved } from "@/app/view/editor/unsaved-holders";

import { agentsByRecentUse } from "./kanban-agent-order";
import { agentLabel, parseAfter } from "./kanban-columns";
import { DoneWhenBox, parseDoneWhen } from "./kanban-done";
import type { KanbanModel } from "./kanban-model";
import type { KanbanAgent } from "./kanban-types";
import { tip } from "@/app/element/tip";

/** `board` is the slug of the board the pane shows: the task is filed there, not on the default board. */
export function KanbanNewTask(props: { model: KanbanModel; agents: KanbanAgent[]; board?: string; onDone: () => void }): JSX.Element {
    const [title, setTitle] = createSignal("");
    const [payload, setPayload] = createSignal("");
    const [agent, setAgent] = createSignal("");
    const [hold, setHold] = createSignal(false);
    // A feature starts as a spec, then its build (the stages spec §5.1); untick for a small fix.
    const [specFirst, setSpecFirst] = createSignal(true);
    const [after, setAfter] = createSignal("");
    const [doneWhen, setDoneWhen] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    // What is typed here is kept nowhere else, so a window reload would lose it.
    onCleanup(registerRecycleBlocker(() => ((title() + payload() + after()).trim() ? "a new task is typed but not added" : null)));

    const submit = async (e?: Event) => {
        e?.preventDefault();
        if (!title().trim() || busy()) return;
        setBusy(true);
        const res = await props.model.act({
            action: "create",
            title: title().trim(),
            payload: payload().trim() || undefined,
            agent: agent() || undefined,
            hold: hold() || undefined,
            after: parseAfter(after()).length ? parseAfter(after()) : undefined,
            first: specFirst() ? "spec" : undefined,
            board: props.board || undefined,
            done_when: doneWhen().trim() ? parseDoneWhen(doneWhen()) : undefined,
        });
        setBusy(false);
        if (res) props.onDone();
    };

    return (
        <form ref={holdUnsaved(() => ((title() + payload() + after() + doneWhen()).trim() ? t("unsaved.task") : null))} class="kanban-new" onSubmit={(e) => void submit(e)}>
            <TextInput
                density="compact"
                placeholder={t("kanbanBoard.newTask.titlePlaceholder")}
                aria-label={t("kanbanBoard.newTask.titleLabel")}
                value={title()}
                onInput={(e) => setTitle(e.currentTarget.value)}
                autofocus
            />
            <TextArea variant="plain"
                class="kanban-drawer__text"
                rows={4}
                placeholder={t("kanbanBoard.newTask.promptPlaceholder")}
                aria-label={t("kanbanBoard.newTask.promptLabel")}
                value={payload()}
                onInput={(e) => setPayload(e.currentTarget.value)}
            />
            <DoneWhenBox value={doneWhen()} onInput={setDoneWhen} />
            <div class="kanban-drawer__row">
                <TextInput
                    density="compact"
                    placeholder={t("kanbanBoard.newTask.afterPlaceholder")}
                    aria-label={t("kanbanBoard.after.numbersLabel")}
                    value={after()}
                    onInput={(e) => setAfter(e.currentTarget.value)}
                />
                <Select
                    density="compact"
                    ariaLabel={t("kanbanBoard.newTask.whoFor")}
                    value={agent()}
                    onChange={setAgent}
                    options={[
                        { value: "", label: t("kanbanBoard.newTask.forAnyone") },
                        ...agentsByRecentUse(props.agents).map((a) => ({ value: a.name, label: t("kanbanBoard.newTask.forAgent", { name: agentLabel(a) }) })),
                    ]}
                />
                <label
                    class="kanban-new__hold"
                    {...tip(t("kanbanBoard.newTask.specFirstTip"))}
                >
                    <Switch checked={specFirst()} onChange={setSpecFirst} density="compact" ariaLabel={t("kanbanBoard.newTask.specFirst")} />
                    {t("kanbanBoard.newTask.specFirst")}
                </label>
                <label class="kanban-new__hold">
                    <Switch checked={hold()} onChange={setHold} density="compact" ariaLabel={t("kanbanBoard.newTask.onHold")} />
                    {t("kanbanBoard.newTask.onHold")}
                </label>
                <Button
                    type="submit"
                    density="compact"
                    tone="accent"
                    icon="plus"
                    busy={busy()}
                    disabled={!title().trim()}
                >
                    {t("kanbanBoard.newTask.add")}
                </Button>
                <Button density="compact" tone="quiet" onClick={props.onDone}>
                    {t("kanbanBoard.newTask.cancel")}
                </Button>
            </div>
        </form>
    );
}
