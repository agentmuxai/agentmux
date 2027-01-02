// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the Move in pane asks and says around leaving what a run made: Undo and its result, the question before
 *  Run again, and the earlier plans whose agents are still there. */

import { t } from "@/app/i18n/i18n";
import { Button, ConfirmPanel } from "@/app/element/ui";
import { createEffect, createSignal, For, on, Show, type JSX } from "solid-js";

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
    result: {
        undone: boolean;
        removed: string[];
        workspaces: string[];
        notes: string[];
        imported?: number;
        importsKept?: number;
        keptAgents?: boolean;
    };
}): JSX.Element {
    // What went depends on the choice: keeping the agents keeps their imported sessions.
    const said = () => {
        const result = props.result;
        if (!result.undone) return t("moveIn.ready.notUndone");
        if (result.keptAgents) return t("moveIn.ready.kept", { count: result.importsKept ?? 0 });
        if (result.removed.length === 0 && (result.imported ?? 0) > 0) return t("moveIn.import.removed", { count: result.imported ?? 0 });
        const agents = t("moveIn.ready.agentCount", { count: result.removed.length });
        const folders = t("moveIn.ready.folderCount", { count: result.workspaces.length });
        return t("moveIn.ready.removed", { agents, folders });
    };
    // Undo is asked for at the bottom of the pane and answered at the top, of a view that may have been replaced:
    // bring the answer to where the person is looking.
    let line: HTMLParagraphElement | undefined;
    createEffect(
        on(
            () => props.result,
            () => line?.scrollIntoView?.({ block: "nearest" }),
        ),
    );
    return (
        <p class="move-in-muted" ref={line}>
            {said()}
            <For each={props.result.notes}>{(note) => <span class="move-in-muted"> · {note}</span>}</For>
        </p>
    );
}

/** The imported sessions kept with the agents, and the way to remove them after all. */
export function RemoveKept(props: { busy: boolean; onRemove: () => void }): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    return (
        <Show
            when={asking()}
            fallback={
                <div class="move-in-actions">
                    <Button disabled={props.busy} onClick={() => setAsking(true)} data-testid="move-in-remove-kept">
                        {t("moveIn.import.undoRemove")}
                    </Button>
                </div>
            }
        >
            <ConfirmPanel
                destructive
                title={t("moveIn.ready.removeKeptTitle")}
                confirmLabel={t("moveIn.import.undoRemove")}
                cancelLabel={t("moveIn.ready.cancel")}
                onConfirm={() => {
                    setAsking(false);
                    props.onRemove();
                }}
                onCancel={() => setAsking(false)}
            >
                {t("moveIn.ready.removeKeptAsk")}
            </ConfirmPanel>
        </Show>
    );
}

export function ReadyUndo(props: {
    /** An import with no agent made: there is nothing to keep, and the words are about the sessions only. */
    importOnly?: boolean;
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
                        {props.importOnly ? t("moveIn.import.undo") : t("moveIn.ready.undo")}
                    </Button>
                </div>
            }
        >
            <p class="move-in-muted">{props.importOnly ? t("moveIn.import.undoHint") : t("moveIn.ready.undoHint")}</p>
            <label class="move-in-summary__confirm">
                <input type="checkbox" checked={keepRecord()} onChange={(e) => setKeepRecord(e.currentTarget.checked)} />
                <span>{t("moveIn.ready.undoKeepRecord")}</span>
            </label>
            <div class="move-in-actions">
                <Button tone="danger" disabled={props.ready.busy()} onClick={() => props.ready.undo(false, keepRecord())} data-testid="move-in-undo-confirm-remove">
                    {props.importOnly ? t("moveIn.import.undoRemove") : t("moveIn.ready.undoRemove")}
                </Button>
                <Show when={!props.importOnly}>
                    <Button disabled={props.ready.busy()} onClick={() => props.ready.undo(true, keepRecord())} data-testid="move-in-undo-confirm-keep">
                        {t("moveIn.ready.undoKeep")}
                    </Button>
                </Show>
                <Button tone="quiet" onClick={() => props.ready.setConfirming(false)} data-testid="move-in-undo-cancel">
                    {t("moveIn.ready.cancel")}
                </Button>
            </div>
        </Show>
    );
}
