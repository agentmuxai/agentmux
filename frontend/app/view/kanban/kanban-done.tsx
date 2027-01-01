// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What a card says "done" means (SPEC_KANBAN_DONE_MEANS_2026_12_22.md §4): the count on the card, the list when it is
// open, the confirm before accepting past an unmet point, and the box a new task takes them in. What a holder says is
// drawn as a claim; what AgentMux checked itself is drawn as a fact.

import { createEffect, createSignal, For, type JSX, on, Show } from "solid-js";

import { Button, ConfirmPanel, Pill, TextArea } from "@/app/element/ui";
import { t as tr } from "@/app/i18n/i18n";
import { Linkified } from "@/app/links/linkified";

import { surfaceOf } from "./kanban-links";
import type { KanbanCardDone, KanbanDonePoint, KanbanDoneWhen, KanbanTask } from "./kanban-types";
import "./kanban-done.scss";

/** The rounds after which srv puts a task on hold. */
const MAX_ROUNDS = 3;

/** The points of `task` that are not met. */
export function unmetPoints(task: KanbanTask): KanbanDonePoint[] {
    return (task.card.done?.points ?? []).filter((p) => p.standing !== "met");
}

/** "waiting: merge" or "waiting: checks" when a check is all a card waits on; null otherwise. */
export function waitingWords(done: KanbanCardDone | null | undefined): string | null {
    if (!done?.waiting) return null;
    const merge = done.points.some((p) => p.kind === "merged" && p.standing === "waiting");
    return merge ? tr("kanban.done.waitingMerge") : tr("kanban.done.waitingChecks");
}

/** The lines of the New task box, as `done_when`: a line that reads as a check is that check. */
export function parseDoneWhen(text: string): KanbanDoneWhen[] {
    return text
        .split("\n")
        .map((line) => line.trim())
        .filter(Boolean)
        .map((line) => {
            const said = line.toLowerCase().replace(/\.$/, "");
            if (said === "pull request merged") return { check: "merged" as const };
            if (said === "checks pass") return { check: "checks" as const };
            return line;
        });
}

/** On the card: `done 2/3`, and what it waits on when that is all it waits on. */
export function DonePills(props: { task: KanbanTask }): JSX.Element {
    return (
        <Show when={props.task.card.done?.points.length ? props.task.card.done : null}>
            {(done) => (
                <>
                    <Pill
                        icon="flag-checkered"
                        tone={done().met === done().points.length ? "ok" : "neutral"}
                        title={tr("kanban.done.pillTip", { met: String(done().met), total: String(done().points.length) })}
                    >
                        {tr("kanban.done.pill", { met: String(done().met), total: String(done().points.length) })}
                    </Pill>
                    <Show when={waitingWords(done())}>{(words) => <Pill icon="hourglass-half">{words()}</Pill>}</Show>
                    <Show when={done().unanswered}>
                        <Pill icon="circle-question" tone="warn" title={tr("kanban.done.unansweredLine")}>
                            {tr("kanban.done.unanswered")}
                        </Pill>
                    </Show>
                </>
            )}
        </Show>
    );
}

/** The numbers of the card's pull requests in `state`, as "#41, #42". */
function prNumbers(task: KanbanTask, state: "open" | "merged"): string {
    return (task.card.prs ?? [])
        .filter((p) => p.state === state)
        .map((p) => `#${p.number}`)
        .join(", ");
}

/** What AgentMux itself reads for a checked point. */
function checkedWords(task: KanbanTask, point: KanbanDonePoint): string {
    const merged = prNumbers(task, "merged");
    const open = prNumbers(task, "open");
    if (point.standing === "met") {
        const what = point.kind === "merged" ? tr("kanban.done.merged") : tr("kanban.done.checksPass");
        return [what, merged || open].filter(Boolean).join(", ");
    }
    if (point.standing === "failed") return [tr("kanban.done.checksFail"), open || merged].filter(Boolean).join(", ");
    const waiting = point.kind === "merged" ? tr("kanban.done.waitingMerge") : tr("kanban.done.waitingChecks");
    return open ? `${waiting} (${open})` : waiting;
}

// A point that is neither met nor failed is an empty outline: a filled square reads as ticked or disabled.
const MARKS: Record<KanbanDonePoint["standing"], string> = {
    met: "square-check",
    unanswered: "square",
    failed: "square-xmark",
    waiting: "square",
};

function PointLine(props: { task: KanbanTask; point: KanbanDonePoint }): JSX.Element {
    const p = () => props.point;
    // A reviewer's mark carries its own words; a checked point otherwise reads what AgentMux sees.
    const failedBy = () => (p().standing === "failed" && p().by ? p().by : "");
    return (
        <li class="kanban-done__point" classList={{ [`kanban-done__point--${p().standing}`]: true }}>
            <i class={`fa-${MARKS[p().standing] === "square" ? "regular" : "solid"} fa-${MARKS[p().standing]}`} aria-hidden="true" />
            <div class="kanban-done__body">
                <span>
                    <Linkified text={p().text} surface={surfaceOf(props.task)} />
                </span>
                <Show when={failedBy()}>
                    {(who) => <span class="kanban-done__claim">{tr("kanban.done.notMet", { who: who(), words: p().evidence })}</span>}
                </Show>
                <Show when={!failedBy() && p().kind === "evidence" && p().evidence}>
                    <span class="kanban-done__claim">
                        <Linkified text={tr("kanban.done.holderSays", { words: p().evidence })} surface={surfaceOf(props.task)} />
                    </span>
                </Show>
                <Show when={!failedBy() && p().kind !== "evidence"}>
                    <span class="kanban-done__checked">{checkedWords(props.task, p())}</span>
                </Show>
            </div>
        </li>
    );
}

/** The open card's list. */
export function DoneSection(props: { task: KanbanTask }): JSX.Element {
    return (
        <Show when={props.task.card.done?.points.length ? props.task.card.done : null}>
            {(done) => (
                <section class="kanban-drawer__section kanban-done">
                    <h4 class="kanban-done__head">
                        <span>{tr("kanban.done.heading")}</span>
                        <span class="kanban-done__count">
                            {tr("kanban.done.count", { met: String(done().met), total: String(done().points.length) })}
                        </span>
                    </h4>
                    <ul class="kanban-done__list">
                        <For each={done().points}>{(point) => <PointLine task={props.task} point={point} />}</For>
                    </ul>
                    <Show when={done().sent_back}>
                        <p class="kanban-done__note kanban-done__note--back">
                            {tr("kanban.done.sentBack", { n: String(done().rounds), max: String(MAX_ROUNDS), what: done().sent_back })}
                        </p>
                    </Show>
                    <Show when={done().unanswered}>
                        <p class="kanban-done__note">{tr("kanban.done.unansweredLine")}</p>
                    </Show>
                    <Show when={done().holder_changed}>
                        <p class="kanban-done__note">{tr("kanban.done.holderChanged")}</p>
                    </Show>
                </section>
            )}
        </Show>
    );
}

/** Accept, asking in the card first when a point is not met. */
export function AcceptButton(props: {
    task: KanbanTask;
    label: string;
    title?: string;
    busy: boolean;
    onAccept: () => unknown;
}): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    let button: HTMLSpanElement | undefined;
    // Another task in the same drawer was not asked about.
    createEffect(on(() => props.task.id, () => setAsking(false), { defer: true }));
    const close = () => {
        setAsking(false);
        button?.querySelector("button")?.focus();
    };
    return (
        <>
            <span ref={(el) => (button = el)}>
                <Button
                    density="compact"
                    tone="accent"
                    icon="check"
                    disabled={props.busy}
                    title={props.title}
                    onClick={() => (unmetPoints(props.task).length ? setAsking(true) : props.onAccept())}
                >
                    {props.label}
                </Button>
            </span>
            <Show when={asking() && unmetPoints(props.task).length > 0}>
                <ConfirmPanel
                    class="kanban-done__confirm"
                    headless
                    title={tr("kanban.done.confirmTitle")}
                    confirmLabel={tr("kanban.done.confirm")}
                    cancelLabel={tr("kanban.done.keep")}
                    onConfirm={async () => {
                        await props.onAccept();
                        setAsking(false);
                    }}
                    onCancel={close}
                >
                    <ul class="kanban-done__unmet">
                        <For each={unmetPoints(props.task)}>{(p) => <li>{p.text}</li>}</For>
                    </ul>
                </ConfirmPanel>
            </Show>
        </>
    );
}

/** The New task form's box, one point per line. */
export function DoneWhenBox(props: { value: string; onInput: (text: string) => void; placeholder?: string }): JSX.Element {
    return (
        <TextArea
            variant="plain"
            class="kanban-drawer__text"
            rows={3}
            placeholder={props.placeholder ?? tr("kanban.done.newPlaceholder")}
            aria-label={tr("kanban.done.newLabel")}
            value={props.value}
            onInput={(e) => props.onInput(e.currentTarget.value)}
        />
    );
}
