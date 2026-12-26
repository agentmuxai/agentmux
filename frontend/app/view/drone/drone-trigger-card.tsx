// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The When-to-run card: what starts this drone, a strip above the canvas (so it never covers a
// node). The drone owns its triggers now (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md
// §3.1, §4.3): each tile is one trigger saved with the drone — its kind's icon, its name, how it
// starts — with Edit, Run now, Pause/Resume and Delete on it. Editing only changes the draft (the
// builder's Save persists); Pause, Resume and Run now act at once through jobs.act. A manual
// trigger with nothing extra on it is the by-hand run under another name, so it shares the By
// hand tile instead of doubling it; a constrained manual trigger keeps its own tile. The tiles
// wrap to the pane's width instead of running off it in one long line.

import { For, Show, createEffect, createSignal, untrack, type JSX } from "solid-js";

import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { makeIconClass } from "@/util/util";
import type { DroneTrigger } from "@/types/rpc/DroneTrigger";
import type { DroneViewModel } from "./drone-model";
import { DroneFireAgents } from "./drone-fire-agents";
import { isTriggerOff, isUnsavedTrigger, manualTriggerConstrained, triggerKindIcon, triggerKindLabel } from "./drone-trigger-kind";
import { TriggerEditor } from "./drone-trigger-editor";

/** One trigger's tile: its name and start, and the things you do to it. Editing opens the inline editor. */
function TriggerTile(props: { model: DroneViewModel; trigger: DroneTrigger; busy: () => boolean; act: (trigger: DroneTrigger, action: "pause" | "resume" | "run_now") => Promise<void>; edit: (trigger: DroneTrigger) => void }): JSX.Element {
    // Read the draft's trigger by id each time, so a pause/resume landing in the draft shows here.
    const trigger = () => props.model.triggersAtom().find((t) => t.id === props.trigger.id) ?? props.trigger;
    const saved = () => !isUnsavedTrigger(trigger());
    const paused = () => isTriggerOff(trigger());
    const editLabel = () => `${t("drone.when.edit")} ${trigger().name}`;
    return (
        <div class="drone-trigger-tile">
            <Button tone="quiet" class="drone-trigger-tile-main" aria-label={editLabel()} onClick={() => props.edit(trigger())}>
                <i class={`drone-trigger-tile-icon ${makeIconClass(triggerKindIcon(trigger().kind, trigger().source), false)}`} aria-hidden="true" />
                <span class="drone-trigger-tile-text">
                    <span class="drone-trigger-tile-name" {...tip(trigger().name)}>
                        {trigger().name}
                    </span>
                    <span class="drone-trigger-tile-kind">{triggerKindLabel(trigger().kind, trigger().source)}</span>
                </span>
            </Button>
            <Show when={paused()}>
                <span class="drone-trigger-tile-paused">{trigger().paused_reason || t("drone.when.paused")}</span>
            </Show>
            <div class="drone-trigger-tile-actions">
                <Button density="compact" disabled={!saved() || paused() || props.busy()} onClick={() => props.act(trigger(), "run_now")}>
                    {t("drone.when.runNow")}
                </Button>
                <Button density="compact" disabled={!saved() || props.busy()} onClick={() => props.act(trigger(), paused() ? "resume" : "pause")}>
                    {paused() ? t("drone.when.resume") : t("drone.when.pause")}
                </Button>
                <Button density="compact" onClick={() => props.edit(trigger())}>
                    {t("drone.when.edit")}
                </Button>
                <Button density="compact" disabled={props.busy()} onClick={() => props.model.removeTrigger(trigger().id)}>
                    {t("drone.when.delete")}
                </Button>
            </div>
        </div>
    );
}

/** A Resume that lets the drone change things outside AgentMux, asked about in the card with what it will do. */
type TurnOnQuestion = { trigger: DroneTrigger; text: string; lines: string[] };

const TurnOnPanel = (p: { asked: TurnOnQuestion; onConfirm: () => Promise<void>; onCancel: () => void }): JSX.Element => (
    <ConfirmPanel
        operatorOnly
        title={t("drone.when.turnOnTitle", { name: p.asked.trigger.name })}
        confirmLabel={t("drone.when.turnOnConfirm")}
        cancelLabel={t("drone.when.turnOnCancel")}
        onConfirm={() => p.onConfirm()}
        onCancel={() => p.onCancel()}
    >
        <p class="drone-trigger-note">{p.asked.text}</p>
        <ul class="drone-trigger-turn-on">
            <For each={p.asked.lines}>{(line) => <li>{line}</li>}</For>
        </ul>
    </ConfirmPanel>
);

export const WhenToRunCard = (p: { model: DroneViewModel }): JSX.Element => {
    const m = p.model;
    // Stored manual triggers with nothing extra are the by-hand run; constrained ones keep a tile.
    const shown = (): DroneTrigger[] => m.triggersAtom().filter((trigger) => trigger.kind !== "manual" || manualTriggerConstrained(trigger));
    const canRun = () => m.validate().ok && !m.runningAtom();
    const [editing, setEditing] = createSignal<DroneTrigger | null | "new">(null);
    // An editor belongs to the draft it was opened on: New, Open, a reload and a save (which hands
    // unsaved triggers their real ids) all replace the draft, and the editor must close with it
    // rather than write its trigger into whatever draft is current.
    createEffect(() => {
        m.draftGenerationAtom();
        if (untrack(() => editing()) != null) setEditing(null);
    });
    const [busyId, setBusyId] = createSignal("");
    const [actError, setActError] = createSignal("");
    // A Resume that lets the drone change things outside AgentMux is asked about here, in the card, with what it will do.
    const [turnOn, setTurnOn] = createSignal<TurnOnQuestion | null>(null);
    const act = async (trigger: DroneTrigger, action: "pause" | "resume" | "run_now", confirmed = false) => {
        setBusyId(trigger.id);
        setActError("");
        setTurnOn(null);
        try {
            const result = await m.actOnTrigger(trigger.id, action, confirmed);
            if (result.needs_confirmation === "turn_on") setTurnOn({ trigger, text: result.error ?? "", lines: result.lines ?? [] });
            else if (!result.ok) setActError(result.error || t("drone.when.actFailed"));
        } catch (e) {
            // srv refuses with a sentence that says why (jobs.act answers it as the error).
            const reason = e instanceof Error ? e.message : "";
            setActError(reason ? t("drone.when.actRefused", { reason }) : t("drone.when.actFailed"));
        } finally {
            setBusyId("");
        }
    };
    return (
        <section class="drone-trigger" style={{ zoom: m.zoom() }} aria-label={t("drone.when.title")}>
            <h3 class="drone-trigger-title">{t("drone.when.title")}</h3>
            <div class="drone-trigger-tiles">
                <Button
                    class="drone-trigger-tile"
                    disabled={!canRun()}
                    aria-label={`${t("drone.trigger.byHand")} · ${m.runningAtom() ? t("drone.trigger.running") : t("drone.trigger.run")}`}
                    onClick={() => m.run()}
                >
                    <i class={`drone-trigger-tile-icon ${makeIconClass("hand", false)}`} aria-hidden="true" />
                    <span class="drone-trigger-tile-name">{t("drone.trigger.byHand")}</span>
                    <span class="drone-trigger-tile-kind">{m.runningAtom() ? t("drone.trigger.running") : t("drone.trigger.run")}</span>
                </Button>
                <For each={shown()}>
                    {(trigger) => (
                        <TriggerTile
                            model={m}
                            trigger={trigger}
                            // While this trigger's editor is open its actions rest: the editor holds the trigger as
                            // it was when opened, and saving it over a pause that landed meanwhile would undo the pause.
                            busy={() => busyId() === trigger.id || (editing() != null && editing() !== "new" && (editing() as DroneTrigger).id === trigger.id)}
                            act={(tr, a) => act(tr, a)}
                            edit={(tr) => setEditing(tr)}
                        />
                    )}
                </For>
            </div>
            <Show keyed when={turnOn()}>
                {(asked) => <TurnOnPanel asked={asked} onConfirm={() => act(asked.trigger, "resume", true)} onCancel={() => setTurnOn(null)} />}
            </Show>
            <Show when={actError()}>
                <p class="drone-trigger-note drone-trigger-note-error" role="alert">
                    {actError()}
                </p>
            </Show>
            <Show when={shown().length === 0}>
                <p class="drone-trigger-note">{t("drone.when.none")}</p>
            </Show>
            <div class="drone-trigger-add">
                <Button density="compact" disabled={editing() != null} onClick={() => setEditing("new")}>
                    {t("drone.when.addTrigger")}
                </Button>
            </div>
            <Show when={editing() === "new"}>
                <TriggerEditor model={m} trigger={null} onClose={() => setEditing(null)} />
            </Show>
            {/* Keyed: moving straight from one trigger's editor to another's builds it afresh for the new trigger. */}
            <Show when={editing() != null && editing() !== "new" ? (editing() as DroneTrigger) : undefined} keyed>
                {(trigger) => <TriggerEditor model={m} trigger={trigger} onClose={() => setEditing(null)} />}
            </Show>
            <Show when={m.draftAtom().id}>
                <DroneFireAgents droneId={() => m.draftAtom().id} />
            </Show>
        </section>
    );
};
