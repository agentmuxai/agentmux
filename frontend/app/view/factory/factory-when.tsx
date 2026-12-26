// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A factory's "When to run": the drones that add a task to its board, and a form that makes one. It is the Drone's own
// schedule form and its own save (there is no second scheduler): a drone with one Task step on this board. Nothing is made
// or switched on until Save.

import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { createStore } from "solid-js/store";

import { openDestination } from "@/app/deeplinks/open";
import { Button, Field, Pill, TextArea, TextInput } from "@/app/element/ui";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { DroneTrigger } from "@/types/rpc/DroneTrigger";

import { formFromTrigger, triggerFromForm, WhenFields, type TriggerForm } from "../drone/drone-trigger-editor";
import { isTriggerOff, triggerKindIcon, triggerKindLabel } from "../drone/drone-trigger-kind";
import { defaultViewport } from "../drone/drone-types";
import type { KanbanBoardInfo } from "../kanban/kanban-types";
import { describeCron } from "../warden-jobs/jobs-format";
import { makeIconClass } from "@/util/util";

import "../drone/drone-view.scss";

/** Whether a step of `drone` adds a task to `board`. A step that only adds a note to a task does not. */
export function filesOnBoard(drone: DroneDefinition, board: { slug: string; name: string }): boolean {
    const names = [board.slug.toLowerCase(), board.name.toLowerCase()];
    return drone.graph.nodes.some(
        (n) => n.data.kind === "task" && !String(n.data.note_task ?? "").trim() && names.includes(String(n.data.board ?? "").trim().toLowerCase())
    );
}

function startWords(trigger: DroneTrigger): string {
    if (trigger.kind === "cron") return describeCron(trigger.cron, trigger.tz || "UTC");
    return triggerKindLabel(trigger.kind, trigger.source);
}

function AddForm(props: { board: KanbanBoardInfo; onDone: () => void }) {
    const [form, setForm] = createStore<TriggerForm>(formFromTrigger(null));
    const [title, setTitle] = createSignal("");
    const [body, setBody] = createSignal("");
    const [errors, setErrors] = createSignal<string[]>([]);
    const [busy, setBusy] = createSignal(false);

    const save = async () => {
        if (busy()) return;
        const task = title().trim();
        const name = `${props.board.name}: ${task}`;
        const built = triggerFromForm(form, null, name);
        const problems = task ? built.errors : ["Say what the task is.", ...built.errors];
        setErrors(problems);
        if (problems.length > 0) return;
        setBusy(true);
        try {
            await RpcApi.UpsertDroneCommand(TabRpcClient, {
                id: "",
                name,
                description: `Adds a task to the ${props.board.name} factory.`,
                graph: {
                    nodes: [
                        {
                            id: "task-1",
                            type: "task",
                            position: { x: 80, y: 80 },
                            data: { kind: "task", title: task, body: body().trim(), target: "", board: props.board.slug, task_kind: "drone", dedupe: "" },
                        },
                    ],
                    edges: [],
                },
                viewport: defaultViewport(),
                triggers: [{ ...built.trigger, id: "", enabled: true }],
                created_at: 0,
                updated_at: 0,
            });
            props.onDone();
        } catch (e) {
            setErrors([String((e as Error).message ?? e)]);
        } finally {
            setBusy(false);
        }
    };

    return (
        <div class="factory-when__form">
            <Field label="Task to add" layout="compact">
                <TextInput value={title()} onInput={(e) => setTitle(e.currentTarget.value)} placeholder="Check for new bug reports" />
            </Field>
            <Field label="What it should say (optional)" layout="compact">
                <TextArea value={body()} onInput={(e) => setBody(e.currentTarget.value)} rows={2} />
            </Field>
            <WhenFields form={form} set={setForm} off={false} />
            <Show when={errors().length > 0}>
                <ul class="drone-when-errors" role="alert">
                    <For each={errors()}>{(e) => <li>{e}</li>}</For>
                </ul>
            </Show>
            <p class="factory-editor__hint">Nothing runs until you save.</p>
            <div class="factory-when__actions">
                <Button tone="accent" busy={busy()} onClick={() => void save()}>
                    Save and turn on
                </Button>
                <Button tone="quiet" onClick={() => props.onDone()}>
                    Cancel
                </Button>
            </div>
        </div>
    );
}

export function WhenToRun(props: { board: KanbanBoardInfo }) {
    const [drones, setDrones] = createSignal<DroneDefinition[] | null>(null);
    const [failed, setFailed] = createSignal(false);
    const [adding, setAdding] = createSignal(false);
    let reads = 0;
    const load = () => {
        const mine = ++reads;
        void RpcApi.ListDronesCommand(TabRpcClient, {})
            .then((all) => {
                if (mine !== reads) return;
                setDrones(all);
                setFailed(false);
            })
            .catch(() => mine === reads && setFailed(true));
    };
    onMount(() => {
        load();
        onCleanup(onMuxEvent(WpsEvent.DronesChanged, load));
    });
    const connected = () => (drones() ?? []).filter((d) => filesOnBoard(d, props.board));
    const open = (id: string) => void openDestination({ view: "drone", place: "graph", values: { drone: id } }, { source: { kind: "person", via: "click" } });

    return (
        <section class="factory-when" aria-label="When to run">
            <p class="factory-editor__hint">
                A factory is always there. These add work to it on their own; you can also press Run, or add a task on its board.
            </p>
            <Show when={failed()}>
                <p class="factory-editor__hint" role="alert">
                    Couldn't read what is connected.
                </p>
            </Show>
            <ul class="factory-rows">
                <For each={connected()}>
                    {(drone) => (
                        <li class="factory-rows__row">
                            <span class="factory-rows__main">
                                <strong>{drone.name}</strong>
                                <For each={drone.triggers ?? []}>
                                    {(trigger) => (
                                        <span class="factory-when__trigger">
                                            <i class={makeIconClass(triggerKindIcon(trigger.kind, trigger.source), false)} aria-hidden="true" />
                                            {startWords(trigger)}
                                            <Pill tone={isTriggerOff(trigger) ? "neutral" : "ok"}>{isTriggerOff(trigger) ? "Off" : "On"}</Pill>
                                        </span>
                                    )}
                                </For>
                                <Show when={(drone.triggers ?? []).length === 0}>
                                    <span class="factory-when__trigger">Only when you run it in Drone.</span>
                                </Show>
                            </span>
                            <Button density="compact" tone="quiet" onClick={() => open(drone.id)}>
                                Open in Drone
                            </Button>
                        </li>
                    )}
                </For>
            </ul>
            <Show when={drones() !== null && connected().length === 0 && !adding()}>
                <p class="factory-editor__hint">Nothing adds work to this factory on its own yet.</p>
            </Show>
            <Show
                when={adding()}
                fallback={
                    <Button density="compact" icon="plus" onClick={() => setAdding(true)}>
                        Add when to run
                    </Button>
                }
            >
                <AddForm
                    board={props.board}
                    onDone={() => {
                        setAdding(false);
                        load();
                    }}
                />
            </Show>
        </section>
    );
}
