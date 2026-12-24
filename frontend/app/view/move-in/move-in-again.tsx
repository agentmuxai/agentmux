// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the Move in pane asks and says around leaving what a run made: Undo and its result, the question before
 *  Run again, and the earlier plans whose agents are still there. */

import { t } from "@/app/i18n/i18n";
import { Button, ConfirmPanel } from "@/app/element/ui";
import { createSignal, For, Show, type JSX } from "solid-js";

/** An earlier plan whose agents are still there, or whose Undo is unfinished (`agents` 0), as srv lists them. */
export interface EarlierPlan {
    planId: string;
    createdMs: number;
    agents: number;
}

export function EarlierPlans(props: {
    plans: EarlierPlan[];
    day: (ms: number) => string;
    onOpen: (planId: string) => void;
}): JSX.Element {
    return (
        <Show when={props.plans.length > 0}>
            <div class="move-in-earlier" data-testid="move-in-earlier">
                <p class="move-in-muted">{t("moveIn.earlier.title")}</p>
                <For each={props.plans}>
                    {(plan) => (
                        <div class="move-in-actions">
                            <span>
                                {plan.agents > 0
                                    ? t("moveIn.earlier.item", { count: plan.agents, day: props.day(plan.createdMs) })
                                    : t("moveIn.earlier.unfinished", { day: props.day(plan.createdMs) })}
                            </span>
                            <Button onClick={() => props.onOpen(plan.planId)}>{t("moveIn.earlier.open")}</Button>
                        </div>
                    )}
                </For>
            </div>
        </Show>
    );
}

/** "Run again", which asks first when this run made agents: the pane moves on to the new plan. */
export function RunAgain(props: { asks: boolean; agentsGone: boolean; onAgain: () => void }): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    return (
        <Show
            when={asking()}
            fallback={
                <div class="move-in-actions">
                    <Button onClick={() => (props.asks ? setAsking(true) : props.onAgain())} data-testid="move-in-again">
                        {t("moveIn.again")}
                    </Button>
                </div>
            }
        >
            <ConfirmPanel
                title={t("moveIn.againAsk.title")}
                confirmLabel={t("moveIn.again")}
                cancelLabel={t("moveIn.ready.cancel")}
                onConfirm={() => {
                    setAsking(false);
                    props.onAgain();
                }}
                onCancel={() => setAsking(false)}
            >
                {props.agentsGone ? t("moveIn.againAsk.unfinished") : t("moveIn.againAsk.body")}
            </ConfirmPanel>
        </Show>
    );
}

export function UndoNote(props: {
    result: { undone: boolean; removed: string[]; workspaces: string[]; notes: string[] };
}): JSX.Element {
    return (
        <p class="move-in-muted">
            {props.result.undone
                ? t("moveIn.ready.removed", {
                      agents: String(props.result.removed.length),
                      folders: String(props.result.workspaces.length),
                  })
                : t("moveIn.ready.notUndone")}
            <For each={props.result.notes}>{(note) => <span class="move-in-muted"> · {note}</span>}</For>
        </p>
    );
}

export function ReadyUndo(props: {
    ready: {
        confirming: () => boolean;
        setConfirming: (value: boolean) => void;
        busy: () => boolean;
        undo: (keepAgents: boolean, keepRecord: boolean) => unknown;
    };
}): JSX.Element {
    const [keepRecord, setKeepRecord] = createSignal(false);
    return (
        <Show
            when={props.ready.confirming()}
            fallback={
                <div class="move-in-actions">
                    <Button tone="danger" disabled={props.ready.busy()} onClick={() => props.ready.setConfirming(true)} data-testid="move-in-undo">
                        {t("moveIn.ready.undo")}
                    </Button>
                </div>
            }
        >
            <p class="move-in-muted">{t("moveIn.ready.undoHint")}</p>
            <label class="move-in-summary__confirm">
                <input type="checkbox" checked={keepRecord()} onChange={(e) => setKeepRecord(e.currentTarget.checked)} />
                <span>{t("moveIn.ready.undoKeepRecord")}</span>
            </label>
            <div class="move-in-actions">
                <Button tone="danger" disabled={props.ready.busy()} onClick={() => props.ready.undo(false, keepRecord())} data-testid="move-in-undo-confirm-remove">
                    {t("moveIn.ready.undoRemove")}
                </Button>
                <Button disabled={props.ready.busy()} onClick={() => props.ready.undo(true, keepRecord())} data-testid="move-in-undo-confirm-keep">
                    {t("moveIn.ready.undoKeep")}
                </Button>
                <Button tone="quiet" onClick={() => props.ready.setConfirming(false)} data-testid="move-in-undo-cancel">
                    {t("moveIn.ready.cancel")}
                </Button>
            </div>
        </Show>
    );
}
