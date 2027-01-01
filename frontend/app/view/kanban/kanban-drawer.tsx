// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A task opened on the Kanban: its prompt, the operator's own words, the checklist, links, its history,
// and the moves its column allows (SPEC_WARDEN_KANBAN_2026_10_20.md §6.4, §6.7).

import { createEffect, createMemo, createSignal, For, on, onCleanup, Show, type Accessor, type JSX, type Setter } from "solid-js";

import { Button, IconButton, MenuTrigger, Select, SidePanel, TextArea } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { t as tr } from "@/app/i18n/i18n";
import { holdUnsaved } from "@/app/view/editor/unsaved-holders";
import { createNewPaneBlock } from "@/app/store/block-layout-actions";
import { openLink } from "@/app/store/misc-utils";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { formatAge } from "@/app/view/warden-shared/warden-shared";

import { writeText } from "@/util/clipboard";

import { KanbanAfterSection } from "./kanban-after";
import { moveEntries } from "./kanban-board-picker";
import { refOf } from "./kanban-boards";
import { DrawerGateMarks } from "./kanban-gate-marks";
import { DrawerMedia } from "./kanban-media";
import { DrawerPrs } from "./kanban-prs";
import { stagesOfBoard, type KanbanStage } from "./kanban-stages";
import { DrawerTokens } from "./kanban-tokens";
import { TaskTime } from "./task-timeline";
import { Linkified } from "@/app/links/linkified";
import { holdPlace, markPlace } from "@/app/deeplinks/place-mark";
import { agentStateWords, AgentChip } from "./kanban-card";
import { AcceptButton, DoneSection } from "./kanban-done";
import { surfaceOf } from "./kanban-links";
import { agentLabel, columnOf, isFinishedColumn, isResearchKind, needsReason, ownerLabel, releaseOf, requestedBy } from "./kanban-columns";
import type { KanbanModel } from "./kanban-model";
import type {
    KanbanActRequest,
    KanbanActResult,
    KanbanAfter,
    KanbanAgent,
    KanbanBoardInfo,
    KanbanEpic,
    KanbanEvent,
    KanbanTask,
    KanbanTaskDetail,
} from "./kanban-types";
import { agentsByRecentUse } from "./kanban-agent-order";

/** The dictionary key of each event's line: a sentence with the actor in it ({{who}}). */
const EVENT_KEYS: Record<string, string> = {
    created: "kanban.drawer.event.created",
    filed_for_later: "kanban.drawer.event.filedForLater",
    claimed: "kanban.drawer.event.claimed",
    started: "kanban.drawer.event.started",
    held: "kanban.drawer.event.held",
    unheld: "kanban.drawer.event.unheld",
    assigned: "kanban.drawer.event.assigned",
    edited: "kanban.drawer.event.edited",
    updated: "kanban.drawer.event.updated",
    asked: "kanban.drawer.event.asked",
    answered: "kanban.drawer.event.answered",
    submitted: "kanban.drawer.event.submitted",
    completed: "kanban.drawer.event.completed",
    accepted: "kanban.drawer.event.accepted",
    reopened: "kanban.drawer.event.reopened",
    sent_back: "kanban.drawer.event.sentBack",
    released: "kanban.drawer.event.released",
    handed_back: "kanban.drawer.event.handedBack",
    expired: "kanban.drawer.event.expired",
    cancelled: "kanban.drawer.event.cancelled",
    retried: "kanban.drawer.event.retried",
    linked: "kanban.drawer.event.linked",
    reminded: "kanban.drawer.event.reminded",
    tracked: "kanban.drawer.event.tracked",
    taken_back: "kanban.drawer.event.takenBack",
    reassigned: "kanban.drawer.event.reassigned",
    pr_linked: "kanban.drawer.event.prLinked",
    pr_unlinked: "kanban.drawer.event.prUnlinked",
};

const PR_ADDRESS = /\/pull\/(\d+)$/;

/**
 * The pull request a link or unlink line is about. A person's move keeps the address in `from_state` and any note in the
 * body; an agent's unlink keeps the address in the body.
 */
function prOf(ev: KanbanEvent): { url: string; number: string; note: string } | undefined {
    if (ev.kind !== "pr_linked" && ev.kind !== "pr_unlinked") return undefined;
    for (const url of [ev.from_state, ev.body]) {
        const number = PR_ADDRESS.exec(url)?.[1];
        if (number) return { url, number, note: url === ev.body ? "" : ev.body };
    }
    return undefined;
}

/** The "Give it to…" choice for anyone: no agent in particular. */
const ANYONE = "__anyone";

function EventLine(props: { ev: KanbanEvent; now: number }): JSX.Element {
    const who = () => (props.ev.actor_kind === "operator" ? tr("kanban.drawer.you") : props.ev.actor || tr("kanban.drawer.agentmux"));
    const line = () => {
        const key = EVENT_KEYS[props.ev.kind];
        return key ? tr(key, { who: who() }) : tr("kanban.drawer.event.unknown", { who: who(), kind: props.ev.kind });
    };
    const pr = () => prOf(props.ev);
    const said = () => pr()?.note ?? props.ev.body;
    return (
        <li class="kanban-history__line">
            <span class="kanban-history__age">{formatAge(Math.max(0, props.now - props.ev.at))}</span>
            <span>
                <Linkified text={line()} />
                <Show when={pr()}>
                    {(linked) => (
                        <>
                            {" "}
                            <a
                                href={linked().url}
                                {...tip(linked().url)}
                                onClick={(e) => {
                                    e.preventDefault();
                                    void openLink(linked().url);
                                }}
                            >
                                #{linked().number}
                            </a>
                        </>
                    )}
                </Show>
                <Show when={said()}>
                    {(b) => (
                        <span class="kanban-history__body">
                            : <Linkified text={b()} />
                        </span>
                    )}
                </Show>
            </span>
        </li>
    );
}

interface DrawerProps {
    model: KanbanModel;
    task: KanbanTask;
    agents: KanbanAgent[];
    now: number;
    /** Every board, for "Move to board…" (absent: the task can't be moved). */
    boards?: KanbanBoardInfo[];
    onClose: () => void;
    onOpenAgent: (blockId: string) => void;
    onOpenTask: (id: string) => void;
    /** The epic this task is in. */
    epic?: KanbanEpic;
    onEpicChanged?: () => void;
    /** The epics could not be read, so this task may be in one and not say so. */
    epicUnread?: boolean;
    /** A link opened this task (kanban-section-state.ts `linked`): its place is shown once, then `onPlaced`. */
    place?: { focus: boolean } | null;
    onPlaced?: () => void;
}

/**
 * A link's task is shown (SPEC_DEEP_LINK_FOCUS_2026_11_30.md step 3): its card scrolled to and marked where the board
 * shows it, and the drawer's heading holding the pane's default focus for the mark's time, focused on a person's own
 * open. A filter or column that hides the card leaves the heading alone to show it.
 */
function showLinkedTask(panel: HTMLElement, taskId: string, focus: boolean): void {
    const pane = panel.closest<HTMLElement>("[data-blockid]") ?? panel.parentElement;
    const card = pane?.querySelector<HTMLElement>(`.kanban-card[data-task="${CSS.escape(taskId)}"]`);
    if (card) markPlace(card);
    const heading = panel.querySelector<HTMLElement>(".ui-side-panel__title");
    if (heading) holdPlace(heading, { focus });
}

/** What a cancel takes with a spec: what waits on it, and what waits on those, open or on hold, as srv walks it. */
function waitingChain(of: KanbanTask, tasks: KanbanTask[]): KanbanAfter[] {
    const byId = new Map(tasks.map((task) => [task.id, task]));
    const found = new Map<string, KanbanAfter>();
    const walk = [of];
    for (const task of walk) {
        for (const f of task.card.followers ?? []) {
            if ((f.state !== "open" && f.state !== "held") || found.has(f.id)) continue;
            found.set(f.id, f);
            const whole = byId.get(f.id);
            if (whole) walk.push(whole);
        }
    }
    return [...found.values()];
}

/** What the drawer's parts share: its signals, what it reads off the task, and the two moves it makes. */
interface DrawerState {
    props: DrawerProps;
    t: () => KanbanTask;
    detail: Accessor<KanbanTaskDetail | null>;
    /** The task with its long texts whole: the list carries them cut, so these come from the fetched detail. */
    whole: () => KanbanTask;
    text: Accessor<string>;
    setText: Setter<string>;
    startOn: Accessor<string>;
    setStartOn: Setter<string>;
    busy: Accessor<boolean>;
    confirming: Accessor<{ words: string; req: KanbanActRequest } | null>;
    setConfirming: Setter<{ words: string; req: KanbanActRequest } | null>;
    giveTo: Accessor<string>;
    setGiveTo: Setter<string>;
    cancelBuild: Accessor<boolean>;
    setCancelBuild: Setter<boolean>;
    openFollowers: () => KanbanAfter[];
    /** The stage set of the board the task is on: the names the token bar speaks in. */
    stages: () => KanbanStage[];
    docs: () => { label: string; path: string }[];
    column: () => ReturnType<typeof columnOf>;
    heldByAgent: () => boolean;
    otherAgents: () => KanbanAgent[];
    specUnlocks: () => string;
    runningAgents: () => KanbanAgent[];
    act: (req: KanbanActRequest) => Promise<KanbanActResult | null>;
    refused: () => string | undefined;
    prAct: (req: KanbanActRequest) => Promise<KanbanActResult | null>;
    takeBack: (req: KanbanActRequest) => Promise<void>;
    /** The board it would move to, waiting for the operator's yes because moving drops its dependencies. */
    moving: Accessor<KanbanBoardInfo | null>;
    setMoving: Setter<KanbanBoardInfo | null>;
    moveToBoard: (b: KanbanBoardInfo) => Promise<void>;
}

/** The stage set of the board a task is on, the default one when the board isn't known. */
function stagesOfTaskBoard(task: KanbanTask, boards: KanbanBoardInfo[] | undefined): KanbanStage[] {
    const { board, board_id: boardId } = task.card;
    return stagesOfBoard(boards?.find((b) => b.slug === board || b.id === boardId));
}

/** The shown task with its history, marks and media, read again whenever it changes. */
function createTaskDetail(props: DrawerProps): Accessor<KanbanTaskDetail | null> {
    const t = () => props.task;
    // Re-read the history whenever the task changes on the board. A signal filled by the fetch, never a
    // `createResource`: a pending resource read suspends the nearest `<Suspense>`, which is the pane's, and
    // the whole pane would be swapped for its spinner (and the board come back scrolled to the top).
    // A string, so an equal task after a refresh is the same source and isn't fetched again.
    const [fetched, setFetched] = createSignal<KanbanTaskDetail | null>(null);
    let asked = 0;
    // A gate mark or a clear changes nothing on the task itself: the event names the task to read again.
    const [marked, setMarked] = createSignal(0);
    onCleanup(
        onMuxEvent(WpsEvent.FactoryGate, (e) => {
            if (e.task === t().card.task_ref) setMarked((n) => n + 1);
        })
    );
    // The token counts move without the task changing, so they are part of the key: the breakdown follows them.
    const key = createMemo(() => `${t().id}|${t().updated_at}|${t().card.updated_at}|${t().card.tokens?.calls ?? 0}|${marked()}`);
    createEffect(
        on(
            key,
            (key) => {
                const id = key.split("|")[0];
                const turn = ++asked;
                void props.model.detail(id).then((d) => {
                    if (turn === asked) setFetched(d);
                });
            }
        )
    );
    // The last answer stays while the same task is read again; another task's is never shown under this one.
    const detail = () => {
        const d = fetched();
        return d && d.task.id === t().id ? d : null;
    };
    return detail;
}

function createDrawerState(props: DrawerProps): DrawerState {
    const t = () => props.task;
    const detail = createTaskDetail(props);
    const whole = () => detail()?.task ?? t();
    const stages = () => stagesOfTaskBoard(t(), props.boards);
    const [text, setText] = createSignal("");
    const [startOn, setStartOn] = createSignal("");
    const [busy, setBusy] = createSignal(false);
    // Taking a task back that has a branch or PR asks first: what srv said, and the move to repeat once confirmed.
    const [confirming, setConfirming] = createSignal<{ words: string; req: KanbanActRequest } | null>(null);
    const [giveTo, setGiveTo] = createSignal("");
    // Cancelling a spec: its build is cancelled too, unless unticked (then held).
    const [cancelBuild, setCancelBuild] = createSignal(true);
    const openFollowers = () => (isResearchKind(t().kind) ? waitingChain(t(), props.model.everything()?.tasks ?? []) : []);
    // The document a task wrote, or, for a build, the one its spec wrote.
    const docs = () => {
        const own = t().card.doc ? [{ label: "", path: t().card.doc as string }] : [];
        // From what it starts after, so a spec finished long ago (off the board) still shows.
        const fromSpecs = (t().card.after ?? [])
            .filter((a) => isResearchKind(a.kind) && a.doc)
            .map((a) => ({ label: `${a.kind} #${a.num}: `, path: a.doc as string }));
        return [...own, ...fromSpecs];
    };
    const column = () => columnOf(t());
    // An agent holds it (claimed, or blocked on a question): the operator can take it back from them.
    const heldByAgent = () => t().state === "claimed" || t().state === "blocked";
    const otherAgents = () => runningAgents().filter((a) => a.name !== t().claimed_by);
    // What accepting a spec unlocks: "Unlocks #1106 'Build: …' for Naki-2".
    const specUnlocks = () =>
        isResearchKind(t().kind)
            ? (t().card.followers ?? [])
                  .filter((f) => f.state === "open" || f.state === "held")
                  .map((f) => tr("kanban.drawer.unlocks", { num: f.num, title: f.title }))
                  .join("; ")
            : "";
    const runningAgents = () => agentsByRecentUse(props.agents.filter((a) => a.state !== "stopped" && a.state !== "gone"));

    // Why the last move was refused, shown where the operator pressed: the board's own line is behind the drawer.
    const [refusal, setRefusal] = createSignal<{ id: string; words: string } | null>(null);
    const refused = () => (refusal()?.id === t().id ? refusal()?.words : undefined);

    const act = async (req: KanbanActRequest) => {
        setBusy(true);
        setRefusal(null);
        const id = t().id;
        const res = await props.model.act({ id, ...req });
        const words = res === null ? props.model.error() : null;
        if (words) setRefusal({ id, words });
        setBusy(false);
        if (res) setText("");
        return res;
    };

    /** A pull request action: it does not clear the operator's unsent words, which `act` does after a move. */
    const prAct = (req: KanbanActRequest) => props.model.act({ id: t().id, ...req });

    /** `release` or `reassign`; when srv asks, show its words and wait for the operator's yes. */
    const takeBack = async (req: KanbanActRequest) => {
        const res = await act(req);
        setConfirming(res && !res.ok && res.confirm ? { words: res.confirm, req } : null);
        if (res?.ok) setGiveTo("");
    };

    // Moving to another board: dependencies stay inside one board, so a task that has any asks first.
    const [moving, setMoving] = createSignal<KanbanBoardInfo | null>(null);
    const hasLinks = () => (t().card.after ?? []).length + (t().card.followers ?? []).length > 0;
    const moveToBoard = async (b: KanbanBoardInfo) => {
        if (hasLinks() && moving()?.slug !== b.slug) {
            setMoving(b);
            return;
        }
        const res = await act({ action: "move", board: b.slug, drop_deps: hasLinks() || undefined });
        if (res) setMoving(null);
    };

    return {
        props, t, detail, whole, text, setText, startOn, setStartOn, busy, confirming, setConfirming, giveTo, setGiveTo,
        cancelBuild, setCancelBuild, openFollowers, docs, column, heldByAgent, otherAgents, specUnlocks,
        runningAgents, act, refused, prAct, takeBack, moving, setMoving, moveToBoard, stages,
    };
}

function DrawerFacts(props: { m: DrawerState }): JSX.Element {
    const m = props.m;
    const t = m.t;
    return (
        <div class="kanban-drawer__facts">
            <Show when={t().claimed_by || t().target_agent}>
                {(name) => (
                    <span>
                        <AgentChip
                            name={name()}
                            display={ownerLabel(t())}
                            agent={t().holder ?? m.props.agents.find((a) => a.name === name())}
                        />
                        <span class="warden-manager-dim"> {agentStateWords((t().holder ?? m.props.agents.find((a) => a.name === name()))?.state)}</span>
                    </span>
                )}
            </Show>
            <span class="warden-manager-dim">{tr("kanban.drawer.askedBy", { who: requestedBy(t()) })}</span>
            <Show when={t().card.repo}>
                <span class="warden-manager-dim">{t().card.repo}{t().card.branch ? ` · ${t().card.branch}` : ""}</span>
            </Show>
            <Show when={t().card.pr_url}>
                <Button density="compact" tone="quiet" icon="code-pull-request" onClick={() => void openLink(t().card.pr_url)}>
                    {tr("kanban.drawer.openPr")}
                </Button>
            </Show>
            <Show when={t().card.pr?.merged_at}>
                {(at) => (
                    <span class="warden-manager-dim">
                        {releaseOf(t())
                            ? tr("kanban.drawer.mergedReleased", { age: formatAge(Math.max(0, m.props.now - at())), release: releaseOf(t()) })
                            : tr("kanban.drawer.merged", { age: formatAge(Math.max(0, m.props.now - at())) })}
                    </span>
                )}
            </Show>
            <DrawerPrs card={t().card} now={m.props.now} act={m.prAct} />
            <DrawerTokens card={t().card} detail={m.detail()?.tokens_detail} stages={m.stages()} />
        </div>
    );
}

/** Why it needs you, what you asked, the task's own words and its checklist. */
function DrawerAbout(props: { m: DrawerState }): JSX.Element {
    const t = props.m.t;
    return (
        <>
            <Show when={needsReason(t())}>
                {(r) => (
                    <p class="kanban-drawer__reason">
                        <Linkified text={r()} surface={surfaceOf(t())} />
                    </p>
                )}
            </Show>

            <Show when={props.m.whole().card.request_text}>
                <section class="kanban-drawer__section">
                    <h4>{tr("kanban.drawer.whatYouAsked")}</h4>
                    <blockquote class="kanban-drawer__quote">
                        <Linkified text={props.m.whole().card.request_text} surface={surfaceOf(t())} />
                    </blockquote>
                </section>
            </Show>

            <section class="kanban-drawer__section">
                <h4>{tr("kanban.drawer.theTask")}</h4>
                <div class="kanban-drawer__payload">
                    <Linkified text={props.m.whole().payload} surface={surfaceOf(t())} />
                </div>
            </section>

            <DoneSection task={t()} />

            <Show when={t().card.checklist.length > 0}>
                <section class="kanban-drawer__section">
                    <h4>{tr("kanban.drawer.checklist")}</h4>
                    <ul class="kanban-checklist">
                        <For each={t().card.checklist}>
                            {(item) => (
                                <li classList={{ "kanban-checklist__done": item.status === "completed", "kanban-checklist__now": item.status === "in_progress" }}>
                                    <i
                                        class={`fa-solid fa-${item.status === "completed" ? "square-check" : item.status === "in_progress" ? "spinner" : "square"}`}
                                        aria-hidden="true"
                                    />
                                    <Linkified text={item.text} surface={surfaceOf(t())} />
                                </li>
                            )}
                        </For>
                    </ul>
                </section>
            </Show>
        </>
    );
}

function DrawerDocs(props: { m: DrawerState }): JSX.Element {
    return (
        <Show when={props.m.docs().length > 0}>
            <section class="kanban-drawer__section">
                <h4>{tr("kanban.drawer.document")}</h4>
                <For each={props.m.docs()}>
                    {(d) => (
                        <div class="kanban-drawer__row">
                            <span class="kanban-drawer__doc">
                                {d.label}
                                {d.path}
                            </span>
                            <Button
                                density="compact"
                                tone="quiet"
                                icon="file-lines"
                                onClick={() => void createNewPaneBlock({ meta: { view: "editor", file: d.path } })}
                            >
                                {tr("kanban.drawer.open")}
                            </Button>
                        </div>
                    )}
                </For>
            </section>
        </Show>
    );
}

/** States where the stored result is why a previous holder handed the task back, not an outcome: a task that
 *  waits, failed, or has a holder now (claimed, or blocked on a question). */
const HANDED_BACK_STATES: ReadonlySet<string> = new Set(["failed", "open", "held", "claimed", "blocked"]);

/** The events that write the stored result: a hand-in, or a hand-back with its reason. */
const HAND_INS: ReadonlySet<string> = new Set(["submitted", "completed"]);
const HAND_BACKS: ReadonlySet<string> = new Set(["released", "handed_back", "taken_back", "reassigned"]);

function resultHeading(state: string, events: KanbanEvent[]): string {
    if (!HANDED_BACK_STATES.has(state)) return tr("kanban.drawer.result");
    // A task sent back still holds what was handed in.
    const last = events.findLast((e) => HAND_INS.has(e.kind) || HAND_BACKS.has(e.kind));
    return tr(last && HAND_INS.has(last.kind) ? "kanban.drawer.lastHandedIn" : "kanban.drawer.lastHandedBack");
}

function DrawerResult(props: { m: DrawerState }): JSX.Element {
    const t = props.m.t;
    return (
        <Show when={props.m.whole().result}>
            <section class="kanban-drawer__section">
                <h4>{resultHeading(t().state, props.m.detail()?.events ?? [])}</h4>
                <div class="kanban-drawer__payload">
                    <Linkified text={props.m.whole().result} surface={surfaceOf(t())} />
                </div>
            </section>
        </Show>
    );
}

/** Take it back from the agent holding it, or give it to another. */
function TakeBackRows(props: { m: DrawerState }): JSX.Element {
    const m = props.m;
    const t = m.t;
    return (
        <Show when={m.heldByAgent()}>
            <Show when={t().holder_unavailable}>
                <p class="warden-manager-dim">
                    {tr("kanban.drawer.cantWork", { who: t().claimed_by ? ownerLabel(t()) : tr("kanban.drawer.itsAgent") })}
                </p>
            </Show>
            <div class="kanban-drawer__row">
                <Button
                    density="compact"
                    icon="rotate-left"
                    disabled={m.busy()}
                    title={tr("kanban.drawer.takeItBackTitle")}
                    onClick={() => m.takeBack({ action: "release" })}
                >
                    {tr("kanban.drawer.takeItBack")}
                </Button>
                <Select
                    value={m.giveTo()}
                    onChange={m.setGiveTo}
                    density="compact"
                    ariaLabel={tr("kanban.drawer.giveAria")}
                    options={[
                        { value: "", label: tr("kanban.drawer.giveTo") },
                        { value: ANYONE, label: tr("kanban.drawer.anyone") },
                        ...m.otherAgents().map((a) => ({ value: a.name, label: `${agentLabel(a)} (${agentStateWords(a.state)})` })),
                    ]}
                />
                <Button
                    density="compact"
                    tone="accent"
                    icon="share"
                    disabled={!m.giveTo() || m.busy()}
                    onClick={() => m.takeBack({ action: "reassign", agent: m.giveTo() === ANYONE ? "" : m.giveTo() })}
                >
                    {tr("kanban.drawer.give")}
                </Button>
            </div>
            <Show when={m.confirming()}>
                {(c) => (
                    <div class="kanban-drawer__confirm" role="alert">
                        <p class="kanban-drawer__reason">{c().words}</p>
                        <div class="kanban-drawer__row">
                            <Button
                                density="compact"
                                tone="danger"
                                icon="rotate-left"
                                disabled={m.busy()}
                                onClick={() => m.takeBack({ ...c().req, confirm: true })}
                            >
                                {tr("kanban.drawer.takeAnyway")}
                            </Button>
                            <Button density="compact" tone="quiet" disabled={m.busy()} onClick={() => m.setConfirming(null)}>
                                {tr("kanban.drawer.leaveIt")}
                            </Button>
                        </div>
                    </div>
                )}
            </Show>
        </Show>
    );
}

/** Start a waiting task on an agent, hold it, or let anyone take it. */
function StartRows(props: { m: DrawerState }): JSX.Element {
    const m = props.m;
    const t = m.t;
    return (
        <Show when={m.column() === "backlog" || m.column() === "specd"}>
            <div class="kanban-drawer__row">
                <Select
                    value={m.startOn()}
                    onChange={m.setStartOn}
                    density="compact"
                    ariaLabel={tr("kanban.drawer.startOnAria")}
                    options={[{ value: "", label: tr("kanban.drawer.startOn") }, ...m.runningAgents().map((a) => ({ value: a.name, label: `${agentLabel(a)} (${agentStateWords(a.state)})` }))]}
                />
                <Button density="compact" tone="accent" icon="play" disabled={!m.startOn() || m.busy()} onClick={() => m.act({ action: "start", agent: m.startOn() })}>
                    {tr("kanban.drawer.start")}
                </Button>
                <Button density="compact" icon={t().state === "held" ? "play" : "pause"} disabled={m.busy()} onClick={() => m.act({ action: "move", hold: t().state !== "held" })}>
                    {t().state === "held" ? tr("kanban.drawer.releaseHold") : tr("kanban.drawer.hold")}
                </Button>
                <Show when={t().target_agent}>
                    <Button density="compact" tone="quiet" disabled={m.busy()} onClick={() => m.act({ action: "move", agent: "" })}>
                        {tr("kanban.drawer.giveAnyone")}
                    </Button>
                </Show>
            </div>
        </Show>
    );
}

/** The operator's words for an answer, a send-back, a reopening or a cancellation. */
function WordsBox(props: { m: DrawerState }): JSX.Element {
    const m = props.m;
    return (
        <Show when={m.t().state === "blocked" || m.t().state === "review"}>
            <TextArea variant="plain"
                class="kanban-drawer__text"
                rows={3}
                placeholder={m.t().state === "blocked" ? tr("kanban.drawer.yourAnswer") : tr("kanban.drawer.whatToFix")}
                value={m.text()}
                onInput={(e) => m.setText(e.currentTarget.value)}
            />
        </Show>
    );
}

/** Answer, accept, send back, reopen, try again, open the agent, and cancel. */
function MoveButtons(props: { m: DrawerState }): JSX.Element {
    const m = props.m;
    const t = m.t;
    return (
        <div class="kanban-drawer__row">
            <Show when={t().state === "blocked"}>
                <Button density="compact" tone="accent" icon="reply" disabled={!m.text().trim() || m.busy()} onClick={() => m.act({ action: "answer", text: m.text() })}>
                    {tr("kanban.drawer.answer")}
                </Button>
            </Show>
            <Show when={t().state === "review"}>
                <AcceptButton
                    task={t()}
                    label={isResearchKind(t().kind) ? tr("kanban.drawer.acceptKind", { kind: t().kind.trim().toLowerCase() }) : tr("kanban.drawer.accept")}
                    title={m.specUnlocks() || undefined}
                    busy={m.busy()}
                    onAccept={() => m.act({ action: "accept" })}
                />
                <Button density="compact" icon="rotate-left" disabled={m.busy()} onClick={() => m.act({ action: "send_back", text: m.text() })}>
                    {tr("kanban.drawer.sendBack")}
                </Button>
            </Show>
            <Show when={t().reopen_by}>
                {(a) => (
                    <Button
                        density="compact"
                        icon="rotate-left"
                        disabled={m.busy()}
                        title={a().you ? tr("kanban.drawer.reopenOwnTitle") : tr("kanban.drawer.reopenTitle", { name: a().name })}
                        onClick={() => m.act({ action: "reopen", text: m.text() })}
                    >
                        {tr("kanban.drawer.reopen")}
                    </Button>
                )}
            </Show>
            <Show when={t().state === "failed"}>
                <Button density="compact" tone="accent" icon="rotate-right" disabled={m.busy()} onClick={() => m.act({ action: "retry" })}>
                    {tr("kanban.drawer.tryAgain")}
                </Button>
            </Show>
            <Show when={t().holder}>
                {(h) => (
                    <Button density="compact" tone="quiet" icon="arrow-up-right-from-square" onClick={() => m.props.onOpenAgent(h().block_id)}>
                        {tr("kanban.drawer.openHolder", { name: h().name })}
                    </Button>
                )}
            </Show>
            <CancelControls m={m} />
        </div>
    );
}

/** Cancel the task, and say what becomes of the builds waiting on a spec. */
function CancelControls(props: { m: DrawerState }): JSX.Element {
    const m = props.m;
    return (
        <>
            <Show when={!isFinishedColumn(m.column()) && m.openFollowers().length > 0}>
                <label class="kanban-new__hold">
                    <input
                        type="checkbox"
                        checked={m.cancelBuild()}
                        onChange={(e) => m.setCancelBuild(e.currentTarget.checked)}
                    />
                    {tr("kanban.drawer.cancelAlso", { tasks: m.openFollowers().map((f) => `#${f.num}`).join(", ") })}
                </label>
            </Show>
            <Show when={!isFinishedColumn(m.column())}>
                <Button density="compact" tone="danger" icon="ban" disabled={m.busy()} onClick={() =>
                        m.act({
                            action: "cancel",
                            text: m.text(),
                            followers: m.openFollowers().length ? (m.cancelBuild() ? "cancel" : "hold") : undefined,
                        })
                    }>
                    {tr("kanban.drawer.cancelTask")}
                </Button>
            </Show>
        </>
    );
}

/** "Move to board…": the boards it isn't on. Not for a task an agent holds (release it first). */
function MoveToBoardRows(props: { m: DrawerState }): JSX.Element {
    const m = props.m;
    const t = m.t;
    const entries = () => moveEntries(m.props.boards ?? [], t().card.board ?? "", (b) => void m.moveToBoard(b));
    return (
        <Show when={entries().length > 0 && !m.heldByAgent()}>
            <div class="kanban-drawer__row">
                <MenuTrigger items={entries()} aria-label={tr("kanban.drawer.boardsAria")}>
                    <Button density="compact" icon="arrow-right-arrow-left" disabled={m.busy()} title={tr("kanban.drawer.moveTitle")}>
                        {tr("kanban.drawer.moveToBoard")}
                    </Button>
                </MenuTrigger>
            </div>
            <Show when={m.moving()}>
                {(b) => (
                    <div class="kanban-drawer__confirm" role="alert">
                        <p class="kanban-drawer__reason">
                            {tr("kanban.drawer.movingWarn", { board: b().name })}
                        </p>
                        <div class="kanban-drawer__row">
                            <Button density="compact" tone="danger" disabled={m.busy()} onClick={() => m.moveToBoard(b())}>
                                {tr("kanban.drawer.moveAndDrop")}
                            </Button>
                            <Button density="compact" tone="quiet" disabled={m.busy()} onClick={() => m.setMoving(null)}>
                                {tr("kanban.drawer.leaveIt")}
                            </Button>
                        </div>
                    </div>
                )}
            </Show>
        </Show>
    );
}

function DrawerActions(props: { m: DrawerState }): JSX.Element {
    return (
        <section class="kanban-drawer__actions" data-toast-avoid>
            <TakeBackRows m={props.m} />
            <StartRows m={props.m} />
            <WordsBox m={props.m} />
            <MoveButtons m={props.m} />
            <Show when={props.m.refused()}>
                {(why) => (
                    <div class="warden-manager-error" role="alert">
                        {why()}
                    </div>
                )}
            </Show>
            <MoveToBoardRows m={props.m} />
        </section>
    );
}

function DrawerHistory(props: { m: DrawerState }): JSX.Element {
    return (
        <section class="kanban-drawer__section">
            <h4>{tr("kanban.drawer.history")}</h4>
            <Show when={props.m.detail()?.events} fallback={<p class="warden-manager-dim">{tr("kanban.drawer.loading")}</p>}>
                {(events) => (
                    <ul class="kanban-history">
                        <For each={events()}>{(ev) => <EventLine ev={ev} now={props.m.props.now} />}</For>
                    </ul>
                )}
            </Show>
        </section>
    );
}

export function KanbanDrawer(props: DrawerProps): JSX.Element {
    const m = createDrawerState(props);
    let panel: HTMLElement | undefined;
    const hold = holdUnsaved(() => (m.text().trim() ? tr("unsaved.note") : null));
    createEffect(
        on(
            () => props.place,
            (place) => {
                if (!place) return;
                const id = props.task.id;
                props.onPlaced?.();
                requestAnimationFrame(() => panel?.isConnected && showLinkedTask(panel, id, place.focus));
            }
        )
    );
    return (
        <SidePanel
            ref={(el) => {
                panel = el;
                hold(el);
            }}
            class="kanban-drawer"
            label={tr("kanban.drawer.taskLabel", { ref: refOf(m.t()).replace(/^#/, "") })}
            lead={
                <>
                    <span class="kanban-card__num">{refOf(m.t())}</span>
                    <IconButton
                        icon="copy"
                        label={tr("kanban.drawer.copyRef", { ref: refOf(m.t()) })}
                        density="compact"
                        onClick={() => void writeText(refOf(m.t()))}
                    />
                </>
            }
            title={m.t().title}
            onClose={m.props.onClose}
        >
            <DrawerFacts m={m} />
            <Show when={props.epicUnread}>
                <div class="kanban-drawer__row" role="alert">
                    {tr("kanban.epics.taskUnread")}
                </div>
            </Show>
            <Show when={props.epic}>
                {(epic) => (
                    <div class="kanban-drawer__row">
                        <span>{tr("kanban.epics.partOf", { ref: epic().epic_ref, name: epic().name })}</span>
                        <Button
                            density="compact"
                            tone="quiet"
                            busy={m.busy()}
                            onClick={() => m.act({ action: "epic_take_out", id: props.task.id }).then(() => props.onEpicChanged?.())}
                        >
                            {tr("kanban.epics.takeOut")}
                        </Button>
                    </div>
                )}
            </Show>
            <DrawerAbout m={m} />

            <KanbanAfterSection model={props.model} task={m.t()} onOpen={props.onOpenTask} />

            <DrawerMedia task={m.t()} items={m.detail()?.media ?? []} now={props.now} busy={m.busy()} onAct={m.act} />
            <DrawerDocs m={m} />
            <DrawerResult m={m} />
            <DrawerGateMarks marks={m.detail()?.gate_marks ?? []} now={props.now} />
            <DrawerActions m={m} />
            <Show when={m.detail()?.task.steps}>
                {(steps) => (
                    <section class="kanban-drawer__section">
                        <h4>{tr("kanban.time.title")}</h4>
                        <TaskTime steps={steps()} stages={m.stages()} now={props.now} />
                    </section>
                )}
            </Show>
            <DrawerHistory m={m} />
        </SidePanel>
    );
}
