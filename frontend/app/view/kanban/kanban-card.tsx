// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// One task on the Kanban (SPEC_WARDEN_KANBAN_2026_10_20.md §6.7), and the dashed card of an agent
// working with no task (§6.6).

import { draggable } from "@atlaskit/pragmatic-drag-and-drop/element/adapter";
import { type Accessor, createEffect, createMemo, For, type JSX, on, onCleanup, Show } from "solid-js";

import { seatTooltipLine } from "@/app/agent-model/seat-format";
import { useFitToPane } from "@/app/backdrop/pane-fit";
import { appLocale, t as tr } from "@/app/i18n/i18n";
import { AgentLink, Linkified } from "@/app/links/linkified";
import { kanbanCardItemType } from "@/app/drag/drag-types";
import { Button, Pill, StatusDot, type StatusTone } from "@/app/element/ui";
import { MOS } from "@/app/store/global";
import { guardControlPress } from "@/app/util/press-on-control";
import { formatAge } from "@/app/view/warden-shared/warden-shared";

import { tip } from "@/app/element/tip";
import { cardAgeTip } from "./kanban-age";
import { agentColor } from "./kanban-colors";
import {
    checklistProgress,
    type ColumnId,
    columnOf,
    isResearchKind,
    needsReason,
    stayReason,
    prLabel,
    askedByYou,
    requestedBy,
    stageWord,
    waitingOn,
    releaseOf,
} from "./kanban-columns";
import { tipWhenCut } from "./kanban-cut-tip";
import { refOf } from "./kanban-boards";
import { DonePills } from "./kanban-done";
import { surfaceOf } from "./kanban-links";
import { CardMedia } from "./kanban-media";
import { PrChip, prChip, PrFlowLine, WaitingOnLine } from "./kanban-prs";
import { seatOf, useSeatIndex } from "./kanban-seats";
import type { KanbanAfter, KanbanAgent, KanbanAgentState, KanbanTask } from "./kanban-types";

/** A linked task's state, as a card's pill says it. */
const LINK_WORDS: Record<string, string> = {
    open: "waiting",
    held: "on hold",
    claimed: "in progress",
    blocked: "needs you",
    review: "in review",
    done: "accepted",
    failed: "failed",
    cancelled: "cancelled",
};

function linkWord(a: KanbanAfter): string {
    return LINK_WORDS[a.state] ?? a.state;
}

export function agentTone(state: KanbanAgentState | undefined): StatusTone {
    switch (state) {
        case "working":
            return "busy";
        case "waiting":
        case "limited":
            return "warn";
        case "error":
        case "signed_out":
            return "error";
        case "idle":
            return "ok";
        default:
            return "idle";
    }
}

function knownStateWords(state: KanbanAgentState): string | undefined {
    switch (state) {
        case "working":
            return tr("kanbanBoard.agentState.working");
        case "waiting":
            return tr("kanbanBoard.agentState.waiting");
        case "idle":
            return tr("kanbanBoard.agentState.idle");
        case "stopped":
            return tr("kanbanBoard.agentState.stopped");
        case "error":
            return tr("kanbanBoard.agentState.error");
        case "limited":
            return tr("kanbanBoard.agentState.limited");
        case "signed_out":
            return tr("kanbanBoard.agentState.signedOut");
        case "gone":
            return tr("kanbanBoard.agentState.gone");
        default:
            return undefined;
    }
}

export function agentStateWords(state: KanbanAgentState | undefined): string {
    // A state srv added that this build doesn't word yet reads as itself.
    return state ? (knownStateWords(state) ?? state) : tr("kanbanBoard.agentState.notHere");
}

/** An agent's name with its live state, the name in its colour when it has one. */
export function AgentChip(props: {
    name: string;
    /** The name to show when the agent is not running, so `agent` has none ("Tess" for "tess-2"). */
    display?: string | null;
    agent?: KanbanAgent | null;
    uid?: string;
    colors?: Record<string, string>;
    /** Its seat as the tooltip: a card's owner (SPEC_AGENT_SEATS_IN_THE_UI_2026_10_23.md §4). */
    showSeat?: boolean;
    /** The name as text, not a link: for a chip that sits inside a button, which must not hold another control. */
    plain?: boolean;
}): JSX.Element {
    // The theme's readable variant of its hue, the one made for text and icons.
    const fit = useFitToPane();
    const nameColor = () => fit(agentColor(props.agent, props.uid, props.colors, "identity"));
    const seats = useSeatIndex();
    const seat = () => (props.showSeat ? seatOf(seats(), props.uid || props.agent?.uid, props.name) : null);
    const shown = () => props.display || props.agent?.display || props.name;
    const agentUid = () => (props.plain ? undefined : props.uid || props.agent?.uid || undefined);
    return (
        <span class="kanban-agent-chip" {...tip(seat() ? `${shown()}: ${seatTooltipLine(seat()!)}` : undefined)}>
            <StatusDot
                tone={agentTone(props.agent?.state)}
                label={`${shown()}: ${agentStateWords(props.agent?.state)}`}
            />
            <span
                class="kanban-agent-chip__name"
                style={nameColor() ? { "--kanban-agent-text": nameColor() } : undefined}
            >
                <Show when={agentUid()} fallback={shown()}>
                    {(id) => <AgentLink id={id()} name={shown()} />}
                </Show>
            </span>
        </span>
    );
}

interface KanbanCardProps {
    task: KanbanTask;
    now: number;
    agents: KanbanAgent[];
    /** The colours of agents not running here, by uid (`agent_colors`). */
    colors?: Record<string, string>;
    onOpen: (t: KanbanTask) => void;
    /** Every task on the board is of one repository: its name tells nothing. */
    oneRepository?: boolean;
}

/** What a card's parts share: its task, its column, why it needs you, who has it, and its edge colour. */
interface CardState {
    props: KanbanCardProps;
    t: () => KanbanTask;
    column: Accessor<ColumnId>;
    reason: Accessor<string | null>;
    who: Accessor<{
        name: string;
        display: string | null | undefined;
        agent: KanbanAgent | null | undefined;
        uid: string | undefined;
    } | null>;
    stripe: Accessor<string | undefined>;
    open: () => void;
    /** The card's element, once it is in the page. */
    el: { current: HTMLDivElement | undefined };
}

function createCardState(props: KanbanCardProps): CardState {
    const t = () => props.task;
    const column = createMemo(() => columnOf(t()));
    const reason = createMemo(() => needsReason(t()) ?? stayReason(t()));
    // Equal by what it says: a new list of agents in which this card's agent is unchanged redraws nothing here.
    const who = createMemo(
        () => {
            const task = t();
            if (task.claimed_by)
                return { name: task.claimed_by, display: task.claimed_by_name, agent: task.holder, uid: task.claimed_by_uid };
            if (task.target_agent)
                return {
                    name: task.target_agent,
                    display: task.target_agent_name,
                    agent: props.agents.find((a) => a.name === task.target_agent) ?? null,
                    uid: task.target_agent_uid,
                };
            return null;
        },
        null,
        {
            equals: (a, b) =>
                a === b || (!!a && !!b && a.name === b.name && a.display === b.display && a.agent === b.agent && a.uid === b.uid),
        }
    );
    // The card's left edge is its agent's colour; a task for no one keeps the plain border.
    const fit = useFitToPane();
    const stripe = createMemo(() => {
        const w = who();
        return w ? fit(agentColor(w.agent, w.uid, props.colors)) : undefined;
    });
    const s: CardState = {
        props,
        t,
        column,
        reason,
        who,
        stripe,
        open: () => props.onOpen(t()),
        el: { current: undefined },
    };
    makeDraggable(s);
    return s;
}

function makeDraggable(s: CardState) {
    const { t, column } = s;
    // An effect, not a mount step: a refresh that moves the task keeps this card, so it follows the column.
    createEffect(() => {
        const el = s.el.current;
        // Only a waiting task moves by drag: to another agent, to Anyone, or onto an agent to start it.
        if (!el || (column() !== "backlog" && column() !== "specd")) return;
        const press = guardControlPress(el);
        const cleanup = draggable({
            element: el,
            canDrag: () => !press.pressedOnControl(),
            getInitialData: () => ({ type: kanbanCardItemType, id: t().id, num: t().card.num }),
        });
        onCleanup(() => {
            cleanup();
            press.dispose();
        });
    });
}

export function KanbanCard(props: KanbanCardProps): JSX.Element {
    const s = createCardState(props);
    const { t, column, stripe, open } = s;
    // Memos with string/number equality: when the shared 10 s clock ticks, an unchanged card's
    // text signal does not fire, so its DOM is left alone.
    const age = createMemo(() => formatAge(Math.max(0, props.now - t().updated_at)));
    // The tooltip formats a date for the locale, too dear to do for every card on every tick. It says the age in the
    // same unit as the label, and when the card moved, so it is made again only when one of those changes.
    const movedAt = createMemo(() => t().updated_at);
    const year = createMemo(() => new Date(props.now).getFullYear());
    const ageTip = createMemo(on([age, movedAt, year, appLocale], () => cardAgeTip(movedAt(), props.now)));
    return (
        <div
            ref={(el) => (s.el.current = el)}
            class="kanban-card"
            data-task={t().id}
            classList={{
                "kanban-card--held": t().state === "held",
                "kanban-card--needs": column() === "needs",
                "kanban-card--cancelled": t().state === "cancelled",
            }}
            style={stripe() ? { "--kanban-agent-color": stripe() } : undefined}
            role="button"
            tabindex={0}
            aria-label={tr("kanbanBoard.card.taskLabel", { num: String(t().card.num), title: t().title })}
            onClick={open}
            onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    open();
                }
            }}
        >
            <div class="kanban-card__title">
                <div class="kanban-card__top">
                    <span class="kanban-card__num">{refOf(t())}</span>
                    <span class="kanban-card__age" {...tip(ageTip())}>
                        {age()}
                    </span>
                </div>
                <span class="kanban-card__text" ref={(el) => tipWhenCut(el, () => t().title)}>
                    <Linkified text={t().title} surface={surfaceOf(t())} />
                </span>
            </div>
            <ReasonOrNote s={s} />
            <WaitingOnLine
                card={t().card}
                holder={() => (
                    <Show when={s.who()} fallback={tr("kanban.prs.itsHolder")}>
                        {(w) => (
                            <Show when={w().uid} fallback={w().display || w().name}>
                                {(id) => <AgentLink id={id()} name={w().display || w().name} />}
                            </Show>
                        )}
                    </Show>
                )}
            />
            <CardMedia task={t()} />
            <div class="kanban-card__meta">
                <WhoChip s={s} />
                <LinkPills s={s} />
                <StatusPills s={s} />
                <FactPills s={s} />
            </div>
            <PrFlowLine card={t().card} />
            <Show when={!askedByYou(t())}>
                <div class="kanban-card__foot">{tr("kanbanBoard.card.from", { who: requestedBy(t()) })}</div>
            </Show>
        </div>
    );
}

function ReasonOrNote({ s }: { s: CardState }) {
    const { t, reason } = s;
    return (
        <>
            <Show when={reason()}>
                {(r) => (
                    <div class="kanban-card__reason">
                        <i class="fa-solid fa-circle-exclamation" aria-hidden="true" />
                        {/* One span: the line is a flex row, and each text run and link would otherwise be its own column. */}
                        <span>
                            <Linkified text={r()} surface={surfaceOf(t())} />
                        </span>
                    </div>
                )}
            </Show>
            <Show when={!reason() && t().card.note}>
                <div class="kanban-card__note">
                    <Linkified text={t().card.note} surface={surfaceOf(t())} />
                </div>
            </Show>
        </>
    );
}

function WhoChip({ s }: { s: CardState }) {
    const { props, who } = s;
    return (
        <Show when={who()}>
            {(w) => <AgentChip name={w().name} display={w().display} agent={w().agent} uid={w().uid} colors={props.colors} showSeat />}
        </Show>
    );
}

/** "quiet 22 min" on a card its holder has done nothing for the quiet time (the same fact the Swarm row shows). */
function QuietPill({ s }: { s: CardState }) {
    const { t, props } = s;
    const since = () => (t().state === "claimed" ? t().holder?.quiet_since_ms : null);
    return (
        <Show when={since()}>
            {(at) => {
                const minutes = createMemo(() => Math.max(1, Math.floor((props.now - at()) / 60_000)));
                return (
                    <Pill icon="clock" title={tr("kanban.quiet.title", { minutes: minutes() })}>
                        {tr("kanban.quiet.label", { minutes: minutes() })}
                    </Pill>
                );
            }}
        </Show>
    );
}

/** On hold, the specs it comes from, what it starts after, and (for a spec) the builds that start after it. */
function LinkPills({ s }: { s: CardState }) {
    const { t, column } = s;
    return (
        <>
            <Show when={t().state === "held"}>
                <Pill icon="pause">{tr("kanbanBoard.state.held")}</Pill>
            </Show>
            <QuietPill s={s} />
            {/* Its spec: "spec #1103 · in review", then "· accepted" once it is Spec'd. */}
            <For each={(t().card.after ?? []).filter((a) => isResearchKind(a.kind))}>
                {(a) => (
                    <Pill icon="file-lines" title={`${a.kind} #${a.num} ${a.title}`}>
                        <span class="kanban-card__spec">{`${a.kind?.trim().toLowerCase()} #${a.num} · ${linkWord(a)}`}</span>
                    </Pill>
                )}
            </For>
            <Show
                when={
                    (column() === "backlog" || column() === "specd") &&
                    waitingOn(t()).filter((a) => !isResearchKind(a.kind)).length > 0
                }
            >
                <Pill
                    icon="hourglass-half"
                    title={tr("kanbanBoard.card.startsAfterTip", {
                        tasks: waitingOn(t())
                            .filter((a) => !isResearchKind(a.kind))
                            .map((a) => `#${a.num} ${a.title}`)
                            .join(", "),
                    })}
                >
                    {tr("kanbanBoard.card.after", {
                        nums: waitingOn(t())
                            .filter((a) => !isResearchKind(a.kind))
                            .map((a) => a.num)
                            .join(", #"),
                    })}
                </Pill>
            </Show>
            {/* A spec's build: what accepting it unlocks. */}
            <Show when={isResearchKind(t().kind)}>
                <For each={t().card.followers ?? []}>
                    {(f) => (
                        <Pill icon="arrow-right" title={`#${f.num} ${f.title}: ${linkWord(f)}`}>
                            {tr("kanbanBoard.card.build", { num: String(f.num) })}
                        </Pill>
                    )}
                </For>
            </Show>
        </>
    );
}

/** What the task is, and where its work has got to: the release, the merge, a cancel. */
function StatusPills({ s }: { s: CardState }) {
    const { t, column } = s;
    return (
        <>
            <Show when={column() === "needs" || column() === "review"}>
                <Pill title={tr("kanbanBoard.card.whatItIs")}>{stageWord(t())}</Pill>
            </Show>
            <Show when={releaseOf(t())}>
                {(tag) => (
                    <Pill icon="box" tone="ok" title={tr("kanbanBoard.card.shipped")}>
                        {tag()}
                    </Pill>
                )}
            </Show>
            <Show when={column() === "merged" && t().card.pr?.merged_at}>
                <Pill icon="code-merge" title={tr("kanbanBoard.card.prMerged")}>
                    {tr("kanbanBoard.card.merged")}
                </Pill>
            </Show>
            <Show when={t().state === "cancelled"}>
                <Pill icon="ban">{tr("kanbanBoard.state.cancelled")}</Pill>
            </Show>
        </>
    );
}

/** Who accepted it, its checklist, its PR, how often it was taken, and its repository. */
function FactPills({ s }: { s: CardState }) {
    const { t, props } = s;
    return (
        <>
            <Show when={t().accepted_by}>
                {(a) => (
                    <Pill icon="user-check" title={a().said ? tr("kanbanBoard.card.acceptedSaid", { name: a().name, said: a().said }) : tr("kanbanBoard.card.acceptedBy", { name: a().name })}>
                        {tr("kanbanBoard.card.acceptedChip", { name: a().name })}
                    </Pill>
                )}
            </Show>
            <Show when={checklistProgress(t())}>{(p) => <Pill icon="list-check">{p()}</Pill>}</Show>
            <DonePills task={t()} />
            <Show
                when={prChip(t().card)}
                fallback={
                    <Show when={t().card.pr_url}>
                        <Pill icon="code-pull-request" tone="accent" title={t().card.pr_url}>
                            {prLabel(t().card.pr_url)}
                        </Pill>
                    </Show>
                }
            >
                <PrChip card={t().card} />
            </Show>
            <Show when={t().attempts > 1}>
                <Pill title={tr("kanbanBoard.card.attemptsTip", { n: String(t().attempts), max: String(t().max_attempts) })}>
                    {tr("kanbanBoard.card.attempt", { n: String(t().attempts), max: String(t().max_attempts) })}
                </Pill>
            </Show>
            <Show when={!props.oneRepository && t().card.repo}>
                <span class="kanban-card__repo">{t().card.repo.replace(/^local:.*[\\/]/, "")}</span>
            </Show>
        </>
    );
}

/** An agent at work with no task (§6.6): its summary, and Track to make it one. */
export function UntrackedCard(props: {
    agent: KanbanAgent;
    onTrack: (a: KanbanAgent) => void;
    onOpenAgent: (a: KanbanAgent) => void;
}): JSX.Element {
    const meta = createMemo(() => MOS.getMuxObjectAtom<Block>(`block:${props.agent.block_id}`)()?.meta ?? {});
    const summary = createMemo(() => {
        const m = meta() as Record<string, unknown>;
        const pick = (k: string) => (typeof m[k] === "string" ? (m[k] as string).trim() : "");
        return pick("term:ambient_summary") || pick("term:last_prompt") || tr("kanbanBoard.agentState.working");
    });
    return (
        <div class="kanban-card kanban-card--untracked">
            <div class="kanban-card__title">
                <span class="kanban-card__text" ref={(el) => tipWhenCut(el, summary)}>
                    {summary()}
                </span>
            </div>
            <div class="kanban-card__meta">
                <AgentChip name={props.agent.name} agent={props.agent} />
                <span class="kanban-card__untracked-label">{tr("kanbanBoard.card.untracked")}</span>
            </div>
            <div class="kanban-card__actions">
                <Button density="compact" icon="thumbtack" onClick={() => props.onTrack(props.agent)}>
                    {tr("kanbanBoard.card.track")}
                </Button>
                <Button
                    density="compact"
                    tone="quiet"
                    icon="arrow-up-right-from-square"
                    onClick={() => props.onOpenAgent(props.agent)}
                >
                    {tr("kanban.drawer.open")}
                </Button>
            </div>
        </div>
    );
}
