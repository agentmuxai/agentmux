// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { useFitToPane } from "@/app/backdrop/pane-fit";
import { isLightThemeActive } from "@/app/block/pane-identity";
import { tip } from "@/app/element/tip";
import { Button, CloseButton, IconButton } from "@/app/element/ui";
import { Tag } from "@/app/element/ui/Tag";
import { useTick } from "@/app/hook/useTick";
import { t } from "@/app/i18n/i18n";
import { subagentStatus } from "@/app/store/agent-status";
import { unavailableOfMeta } from "@/app/store/agent-unavailable";
import { showCopyContextMenu } from "@/app/store/contextmenu";
import { MOS } from "@/app/store/global";
import type { BackgroundTaskView } from "@/app/store/rpc-api";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { isAwaitingUser } from "@/app/store/swarm-line";
import AnsiLine from "@/element/ansiline";
import type { LayoutModel } from "@/layout/lib/layoutModel";
import { formatElapsedClock, formatTimeLeft } from "@/util/format-time";
import { createMemo, createSignal, createUniqueId, For, Show, untrack, type Accessor, type JSX } from "solid-js";
import { requestSubagentName } from "./subagent-naming";
import { AgentCardHead, AgentCardLines } from "./swarm-agent-card";
import { RowHead } from "./swarm-row-head";
import { InitiativesPanel } from "./swarm-initiatives";
import { restingState } from "@/app/store/agent-resting-state";
import { modelFactsForRow, signedOutBySrv } from "./swarm-model-facts";
import { withRejectedKey } from "./swarm-rejected-key";
import { useAgentRowActivation, useSummaryFlash } from "./swarm-agent-row-hooks";
import { otherLines } from "./swarm-background";
import { BackgroundTaskBucket, SubagentBackgroundTasks, visibleBackgroundTasks } from "./swarm-background-tasks";
import { phaseToDisplayStatus, type AgentDisplayStatus } from "./swarm-display-status";
import { Highlight } from "./swarm-filter-bar";
import { highlightWords } from "./swarm-filter-state";
import { remoteAgentKey } from "./swarm-fleet-targets";
import { lastActiveLabel, lastActiveMs } from "./swarm-last-active";
import { longRunningToolRows, type LongRunningToolRow } from "./swarm-longrunning";
import type {
    ActiveCron,
    ActiveShell,
    ActiveSubagent,
    AgentTreeNode,
    DispatchActivityEntry,
    SwarmViewModel,
    TodoItem,
    WorkflowDispatch,
} from "./swarm-model";
import {
    AUTO_RETIRE_DELAY_MS,
    subagentDisplayLabel,
    subagentRowKey,
    subagentToolDetail,
    workflowRetireSignal,
} from "./swarm-model";
import { PARKED_ROW_TITLE } from "./swarm-open-parked";
import { remoteProviderUnknown, SwarmProviderIcon } from "./swarm-provider-icon";
import { remoteChip, remoteLine, seenAgo, type RemoteRow } from "./swarm-remote";
import { swarmRowColors } from "./swarm-row-colors";
import { UnavailableChip } from "./swarm-row-notes";
import { stopReceivingItems, useRegistrationFlag } from "./swarm-row-registration";
import { createRemoteOpen, RemoteOpenName, RemotePairPanel } from "./swarm-remote-open-ui";
import { remoteSeatInfo } from "./swarm-seat-groups";
import { SwarmSeatPill } from "./swarm-seats";
import { AgentStatusChip } from "./swarm-status-chip";
import { SupervisorBucket, supervisorRows } from "./swarm-supervisor";
import "./swarm-view.scss";

/** The block shown in the focused pane — for a multi-tab pane, its active
 *  tab. Reactive to tab switches inside the pane, not just pane focus. */
export function focusedActiveBlockId(
    layoutModel: Pick<LayoutModel, "localTreeStateAtom" | "focusedNode">
): string | null {
    layoutModel.localTreeStateAtom();
    const data = layoutModel.focusedNode()?.data;
    return data?.activeBlockId || data?.blockId || null;
}

/** The Supervisor section's "Clear completed": dismisses every completed or interrupted row shown. */
export function ClearCompletedButton(props: { model: SwarmViewModel; count: number }): JSX.Element {
    return (
        <div class="swarm-toolbar">
            <Button
                density="compact"
                title={t("swarm.clear.tip")}
                onClick={() => props.model.retireAllCompleted()}
            >
                {t("swarm.clear.label", { n: props.count })}
            </Button>
        </div>
    );
}

/**
 * The agents of other AgentMux instances, as rows of the Swarm's one list after
 * this instance's own (docs/specs/SPEC_SWARM_REFINEMENTS_2026_10_17.md §5). Each
 * has the same selection checkbox as a local row. Where it runs (the machine and
 * channel, how it was found, its platform) is on its computer's heading, or on
 * the row itself where there is none
 * (SPEC_SWARM_OTHER_HOSTS_AND_CHANNELS_2026_10_02.md,
 * SPEC_SWARM_REMOTE_AGENTS_PLATFORM_TAG_AND_SELECTION_2026_10_03.md). A stale
 * agent can't be selected and says when it was last seen: it is about to
 * disappear. An agent whose instance reports its state gets the same status chip
 * as a local row, and its summary line under it when it shares one.
 */
export function RemoteAgentRows(props: { model: SwarmViewModel; rows: RemoteRow[] }): JSX.Element {
    return <For each={props.rows}>{(row) => <RemoteAgentRow model={props.model} row={row} />}</For>;
}

/** One agent of another instance, following its row as the list is rebuilt. The last row it
 *  saw stands in while the row is on its way out. */
export function RemoteAgentRowHost(props: {
    rowKey: string;
    rows: Accessor<Map<string, RemoteRow>>;
    model: SwarmViewModel;
    underHeading?: boolean;
}): JSX.Element {
    let last = untrack(() => props.rows().get(props.rowKey))!;
    const row = createMemo(() => (last = props.rows().get(props.rowKey) ?? last));
    return <RemoteAgentRow model={props.model} row={row()} underHeading={props.underHeading} />;
}

export function RemoteAgentRow(props: {
    model: SwarmViewModel;
    row: RemoteRow;
    /** Under its computer's heading, which already says where it runs. */
    underHeading?: boolean;
}): JSX.Element {
    const key = () => remoteAgentKey(props.row.section, props.row.agent);
    const section = () => props.row.section;
    const open = createRemoteOpen(() => props.row);
    return (
        <div
            classList={{
                "swarm-agent-group": true,
                "swarm-remote-agent-group": true,
                "swarm-remote-agent-group--stale": section().stale,
            }}
            data-swarm-key={key()}
        >
            <RowHead
                class="swarm-remote-agent"
                select={
                    <input
                        type="checkbox"
                        class="swarm-agent-select-checkbox"
                        checked={props.model.isSelected(key())}
                        disabled={section().stale}
                        onChange={() => props.model.toggleSelected(key())}
                        title={
                            section().stale
                                ? t("swarm.select.stale")
                                : t("swarm.select.fleet")
                        }
                    />
                }
                status={
                    <Show when={remoteChip(props.row.agent.status, section().stale)}>
                        {(chip) => (
                            <span class="swarm-remote-agent-status" {...tip(chip().label)}>
                                <Show
                                    when={chip().unavailable}
                                    fallback={<AgentStatusChip status={chip().status} awaitingUser={chip().awaitingUser} />}
                                >
                                    {(reason) => <UnavailableChip unavailable={{ reason: reason() }} />}
                                </Show>
                            </span>
                        )}
                    </Show>
                }
                identity={
                    <>
                        <span class="swarm-agent-icon">
                            <SwarmProviderIcon provider={props.row.agent.provider} unknownTitle={remoteProviderUnknown()} />
                        </span>
                        <span class="swarm-agent-label swarm-remote-agent-name">
                            <RemoteOpenName row={props.row} open={open}>
                                <Highlight text={props.row.agent.name} words={highlightWords(props.model, "name")} />
                            </RemoteOpenName>
                        </span>
                    </>
                }
            >
                <SwarmSeatPill seat={remoteSeatInfo(props.row).seat} />
                <Show when={!props.underHeading}>
                    <span class="swarm-remote-title">{section().title}</span>
                    <Tag size="xs">{section().badge}</Tag>
                    <Show when={section().platform}>
                        <Tag size="xs">{section().platform}</Tag>
                    </Show>
                </Show>
                <Show when={section().stale}>
                    <span class="swarm-remote-seen">{seenAgo(section().seenAtMs, Date.now())}</span>
                </Show>
            </RowHead>
            <RemotePairPanel row={props.row} open={open} />
            <Show when={remoteLine(props.row.agent.line, section().stale)}>
                {(line) => (
                    <div class="swarm-remote-agent-line">
                        <Highlight text={line()} words={highlightWords(props.model, "work")} />
                    </div>
                )}
            </Show>
        </div>
    );
}

// ── Status derived from TurnPhase ────────────────────────────────────────

export type { AgentDisplayStatus } from "./swarm-display-status";

/**
 * A subagent runs inside its parent agent's own CLI process — a Task-tool
 * call is synchronous within the parent's turn — so it cannot genuinely
 * still be active once the parent's own turn has ended. The backend already
 * reconciles this (SubagentStatus::Abandoned), but currently only at pane
 * reopen (see docs/specs/SPEC_SUBAGENT_LIFECYCLE_RECONCILIATION_2026_07_12.md
 * Open Question 1) — this is a client-side backstop using the exact same
 * signal (`parentAgentStatus`, fed by GetControllerStatus/controllerstatus,
 * the same turn_active the backend's reconcile_stale_subagents reads) for
 * the mid-session gap until real-time backend reconciliation ships. Purely
 * a DISPLAY decision — never mutates the underlying ActiveSubagent, so
 * grouping (activeCount/retired) keeps reading the real backend status.
 */
export function subagentDisplayStatus(sub: ActiveSubagent, parentAgentStatus: "running" | "idle"): AgentDisplayStatus {
    const status = subagentStatus(sub.status, parentAgentStatus === "running");
    return status.kind === "working" || status.kind === "interrupted" ? status.kind : "idle";
}

/**
 * Seconds remaining on `rowKey`'s auto-linger countdown
 * (SPEC_SWARM_ROW_AUTO_LINGER_COUNTDOWN_2026_08_06), or `null` if it isn't
 * counting down. `tick` is a `useTick(1000)` accessor from the CALLING
 * component — reading it here (rather than owning a timer in this function
 * or the ViewModel) is what makes the returned value recompute every
 * second; this function is otherwise a pure read of `countdownStateAtom`.
 */
export function countdownSecondsRemaining(
    model: SwarmViewModel,
    rowKey: string,
    tick: Accessor<number>
): number | null {
    tick();
    const entry = model.countdownStateAtom().get(rowKey);
    if (entry === undefined) return null;
    // While paused, freeze against the moment pauseCountdown() stamped
    // pausedAt instead of the live clock — otherwise this kept counting
    // down (and clamping at 0) while merely the auto-retire timer was
    // stopped, contradicting the row visibly "pausing" (reagentx P1 on #2440).
    const elapsedMs = (entry.pausedAt ?? Date.now()) - entry.startedAt;
    return Math.max(0, Math.ceil((AUTO_RETIRE_DELAY_MS - elapsedMs) / 1000));
}

// ── Agent root row ───────────────────────────────────────────────────────

/** What identifies an agent's row across rebuilds of the tree. */
export function agentRowKey(node: AgentTreeNode): string {
    return node.blockId ?? `name:${node.agentName}`;
}

/** One agent's row, following its node as the tree is rebuilt. The last node it saw
 *  stands in while the row is on its way out. */
export function AgentRowHost(props: {
    rowKey: string;
    rows: Accessor<Map<string, AgentTreeNode>>;
    focusedBlockId: () => string | null;
    model: SwarmViewModel;
}): JSX.Element {
    let last = untrack(() => props.rows().get(props.rowKey))!;
    const node = createMemo(() => (last = props.rows().get(props.rowKey) ?? last));
    return <AgentRow node={node} focusedBlockId={props.focusedBlockId} model={props.model} rowKey={props.rowKey} />;
}

/** The checkbox that adds the agent to a fleet action (SPEC_MULTI_AGENT_FLEET_CONTROL_2026_08_20.md).
 *  stopPropagation so checking it doesn't also focus the card's own agent pane. */
function AgentSelectCheckbox(props: { node: Accessor<AgentTreeNode>; model: SwarmViewModel }): JSX.Element {
    return (
        <input
            type="checkbox"
            class="swarm-agent-select-checkbox"
            checked={props.model.isSelected(props.node().blockId!)}
            onClick={(e) => e.stopPropagation()}
            onChange={() => props.model.toggleSelected(props.node().blockId!)}
            title={t("swarm.select.fleet")}
        />
    );
}

/** What an agent's row works out from its node and the clock, before it draws anything. */
function createRowSources(node: Accessor<AgentTreeNode>) {
    // The agent's own pane-tab color — same source PaneChrome's `tabColors`
    // memo reads for the tab underline (pane-identity.ts: the pane's pick,
    // else its agent color, else its widget color), so the Swarm row's
    // selected border and hover border always match that agent's actual pane
    // tab (the unselected pane border, for hover) instead of a fixed theme accent
    // (SPEC_SWARM_ROW_AGENT_COLOR_AND_SELECT_TO_FOCUS_2026_09_25.md §2.1-2.2).
    const blockMeta = createMemo(() =>
        node().blockId ? MOS.getMuxObjectAtom<Block>(MOS.makeORef("block", node().blockId))()?.meta : undefined
    );
    // Moved in lightness, only where needed, to read on the Swarm pane's own backdrop.
    const fit = useFitToPane();
    const rowColors = createMemo(() => {
        const { active, hover } = swarmRowColors(blockMeta(), isLightThemeActive());
        return { active: fit(active), hover: fit(hover) };
    });
    // The long-running rows are computed here, not inside LongRunningBucket, so they feed `totalRows`
    // below. Left in the bucket, an agent whose only active work was a promoted Bash/sleep call had
    // `hasChildren() === false`: no expand chevron, collapsed by default, and the children container's
    // `Show when={!collapsed()}` never rendered the bucket at all. That is the single most common case
    // for this feature, so the bucket was invisible exactly when it mattered.
    //
    // Ticks in the view rather than the model because promotion is time-based:
    // the list changes with the clock, not only with backend events.
    const tick = useTick(1000);
    // When the agent last produced output: its age ("3m") beside a resting status. The text
    // changes about once a minute, so the 1 s tick re-renders nothing most ticks.
    const lastActive = createMemo(() => lastActiveMs(blockMeta()));
    const lastActiveText = createMemo(() => {
        tick();
        return lastActiveLabel(lastActive(), Date.now());
    });
    // Background launches never reach this bucket (`longRunningToolRows`
    // excludes them); the Background bucket and the subagent rows show them
    // from the registry, with their real status.
    const longRunningRows = createMemo(() => {
        tick();
        return longRunningToolRows(node().blockId, Date.now());
    });
    const ownBackgroundRows = createMemo(
        () => {
            tick();
            return visibleBackgroundTasks(node().backgroundTasks.own, Date.now());
        },
        undefined,
        { equals: (a, b) => a.length === b.length && a.every((x, i) => x === b[i]) }
    );
    const supervisorDecisions = createMemo(() => supervisorRows(blockMeta()));
    // Out of quota until a reset, or signed out: why a quiet agent is quiet. It counts
    // down with the row's tick, so the chip is gone when the reset passes.
    const rowNow = () => {
        tick();
        return Date.now();
    };
    return {
        blockMeta,
        rowColors,
        lastActive,
        lastActiveText,
        longRunningRows,
        ownBackgroundRows,
        supervisorDecisions,
        rowNow,
    };
}

/** A turn runs, as the pane or srv's live report has it: believed over a runtime row that is late. */
function turnRuns(node: AgentTreeNode, status: AgentDisplayStatus): boolean {
    return status === "working" || status === "tools" || status === "stopping" || node.agentStatus === "running";
}

/** A row's status: its turn's, but srv's "stopped" or "crashed" rather than a resting word once it says so. */
function rowDisplayStatus(node: AgentTreeNode): AgentDisplayStatus {
    const status = phaseToDisplayStatus(node.blockId, node.agentStatus);
    return turnRuns(node, status) ? status : (restingState(node.blockId) ?? status);
}

function createRowState(node: Accessor<AgentTreeNode>, model: SwarmViewModel) {
    const displayStatus = createMemo<AgentDisplayStatus>(() => rowDisplayStatus(node()));
    const collapsed = createMemo(() => model.isAgentCollapsed(node().blockId));
    const sources = createRowSources(node);
    const { blockMeta, longRunningRows, ownBackgroundRows, supervisorDecisions, rowNow } = sources;
    // A question, or a Supervisor pause that needs you, ranks ahead of it (store/agent-status.ts).
    const seen = createMemo(() => {
        if (isAwaitingUser(blockMeta(), node().agentStatus)) return null;
        const stored = unavailableOfMeta(blockMeta(), node().agentStatus === "running", rowNow());
        if (stored) return stored;
        return turnRuns(node(), displayStatus()) ? null : signedOutBySrv(node().blockId);
    });
    const unavailable = withRejectedKey(seen, blockMeta);
    const totalRows = createMemo(() =>
        agentChildRowCount(
            node(),
            longRunningRows().length,
            ownBackgroundRows().length + otherLines(node().leftRunning),
            supervisorDecisions().length
        )
    );
    const hasChildren = createMemo(() => totalRows() > 0);
    const summaryFlash = useSummaryFlash(node);
    const activation = useAgentRowActivation(node, blockMeta);
    // What srv flags for this agent's registration (another instance claiming it, a refused jekt).
    const registrationFlag = useRegistrationFlag(() => node().blockId);
    return {
        node,
        model,
        displayStatus,
        collapsed,
        ...sources,
        unavailable,
        totalRows,
        hasChildren,
        summaryFlash,
        activation,
        registrationFlag,
    };
}

type RowState = ReturnType<typeof createRowState>;

// Rows are `user-select: none` (swarm-view.scss) for the drag/click UX,
// so unlike a normal text pane there's no way to select-and-Copy — the
// pane body's generic Copy-on-selection context menu (block/pane-
// actions.ts) can never fire anything here. This is the only way to
// copy an agent's name or block id out of Swarm. The sub-rows below use the
// same helper. See docs/specs/REPORT_CONTEXT_MENU_GAP_AUDIT_2026_08_07.md.
function onAgentRowContextMenu(s: RowState, e: MouseEvent) {
    showCopyContextMenu(
        [
            { label: t("swarm.copy.agentName"), value: s.node().agentName },
            { label: t("swarm.copy.blockId"), value: s.node().blockId },
        ],
        e,
        stopReceivingItems(s.registrationFlag())
    );
}

// Exported for `swarm-agent-row.render.test.tsx`, which pins the PR #2862
// regression both reviewers caught: an agent whose only activity is a
// long-running tool call must still show the expand affordance and render the
// bucket. Same test-only export precedent as `DispatchActivityFeedEntry`.
export function AgentRow({
    node,
    focusedBlockId,
    model,
    rowKey,
}: {
    node: Accessor<AgentTreeNode>;
    focusedBlockId: () => string | null;
    model: SwarmViewModel;
    /** The key the list orders the row by (swarm-order.ts), for the slide when it moves. */
    rowKey?: string;
}): JSX.Element {
    const s = createRowState(node, model);
    const { activation, rowColors } = s;
    const modelFacts = createMemo(() => modelFactsForRow(s.blockMeta()));
    const [initiativesOpen, setInitiativesOpen] = createSignal(false);
    const id = createUniqueId();

    return (
        <div class="swarm-agent-group" data-swarm-key={rowKey}>
            <div
                classList={{
                    "swarm-agent-card": true,
                    [`swarm-agent-card--${node().agentStatus}`]: true,
                    "swarm-agent-card--active": focusedBlockId() === node().blockId,
                }}
                data-block-id={node().blockId ?? undefined}
                style={{
                    "--swarm-agent-active-border": rowColors().active,
                    "--swarm-agent-hover-border": rowColors().hover,
                }}
                onClick={activation.onClick}
                onPointerDown={activation.onPointerDown}
                onKeyDown={activation.onKeyDown}
                role="button"
                tabIndex={0}
                onMouseDown={activation.onMouseDown}
                onContextMenu={(e) => onAgentRowContextMenu(s, e)}
                // Read as its name and then its state; the status is first in the markup only so the line can wrap round it.
                aria-labelledby={`${id}-name ${id}-status`}
                aria-describedby={`${id}-icon ${id}-marks ${id}-summary ${id}-task ${id}-tool${activation.isParked() ? ` ${id}-hint` : ""}`}
                {...tip(activation.isParked() ? `${node().agentName}: ${PARKED_ROW_TITLE}` : node().agentName)}
            >
                <AgentCardHead
                    id={id}
                    node={node}
                    model={model}
                    blockMeta={s.blockMeta}
                    collapsed={s.collapsed}
                    hasChildren={s.hasChildren}
                    totalRows={s.totalRows}
                    isParked={activation.isParked}
                    lastActive={s.lastActive}
                    lastActiveText={s.lastActiveText}
                    longRunningRows={s.longRunningRows}
                    registrationFlag={s.registrationFlag}
                    unavailable={s.unavailable}
                    displayStatus={s.displayStatus}
                    rowNow={s.rowNow}
                    modelFacts={modelFacts}
                    selectBox={<AgentSelectCheckbox node={node} model={model} />}
                    onInitiatives={() => setInitiativesOpen(true)}
                />
                <AgentCardLines
                    id={id}
                    node={node}
                    model={model}
                    unavailable={s.unavailable}
                    summaryFlash={s.summaryFlash}
                    blockMeta={s.blockMeta}
                    rowNow={s.rowNow}
                />
                {/* `aria-describedby` replaces the description `tip` gives, so what a click does is said from here too. */}
                <Show when={activation.isParked()}>
                    <span id={`${id}-hint`} class="swarm-row-hint" hidden>
                        {PARKED_ROW_TITLE}
                    </span>
                </Show>
            </div>
            <Show when={activation.openRefused()}>
                {(why) => (
                    <div class="swarm-stopped__error" role="alert">
                        {why()}
                    </div>
                )}
            </Show>
            <Show when={initiativesOpen() ? node().blockId : null} keyed>
                {(blockId) => <InitiativesPanel blockId={blockId} meta={s.blockMeta()} onClose={() => setInitiativesOpen(false)} />}
            </Show>
            <RowChildren s={s} />
        </div>
    );
}

/** The buckets under an expanded row, rebuilt whenever its node is replaced. */
function RowChildren({ s }: { s: RowState }) {
    const { model } = s;
    return (
        <Show when={s.collapsed() ? undefined : s.node()} keyed>
            {(current) => (
                <div class="swarm-children">
                    <SupervisorBucket rows={s.supervisorDecisions()} />
                    <TodoBucket
                        rows={current.todoRows}
                        truncated={current.todosTruncated}
                        partial={current.todosPartial}
                    />
                    <AgentToolBucket
                        rows={current.agentToolRows}
                        model={model}
                        parentAgentStatus={current.agentStatus}
                        backgroundBySubagent={current.backgroundTasks.bySubagent}
                    />
                    <WorkflowBucket rows={current.workflowRows} model={model} />
                    <ShellBucket rows={current.shellRows} />
                    <CronBucket rows={current.cronRows} />
                    <LongRunningBucket rows={s.longRunningRows()} />
                    <BackgroundTaskBucket
                        blockId={current.blockId}
                        tasks={s.ownBackgroundRows()}
                        all={current.backgroundTasks}
                        left={current.leftRunning}
                        shells={current.shellRows.length}
                    />
                </div>
            )}
        </Show>
    );
}

// ── Two fixed dispatch-kind buckets (SPEC_SWARM_DISPATCH_NAMING_AND_ROW_
//    MODEL_2026_07_19 §4) — always exactly these two, never data-driven
//    groups; each hides entirely when empty (no "always visible" precedent
//    exists anywhere else in this codebase, see that spec's §6). ─────────

// Todo bucket — the agent's own checklist, pushed by the backend's
// `agent:progress` sweep. Placed FIRST among the buckets: the other four are
// mechanisms the agent is using, this is what it says it is trying to do, and
// intent reads before mechanism.
//
// Rows are rendered in the agent's own order, never sorted here — a checklist
// is an ordered artifact and re-ordering it (by status, say) would be editing
// the agent's meaning rather than displaying it.
function TodoBucket({
    rows,
    truncated,
    partial,
}: {
    rows: TodoItem[];
    truncated: number;
    partial: boolean;
}): JSX.Element {
    const done = () => rows.filter((t) => t.status === "completed").length;
    return (
        <Show when={rows.length > 0}>
            <div class="swarm-bucket swarm-bucket--todo">
                <div class="swarm-bucket-header">
                    <span class="swarm-bucket-label">{t("swarm.bucket.todos")}</span>
                    {/* done/total, not a bare count like the other buckets —
                        for a checklist the useful number is progress. */}
                    <span class="swarm-bucket-count">
                        {done()}/{rows.length}
                    </span>
                </div>
                <For each={rows}>{(todo) => <TodoRow todo={todo} />}</For>
                <Show when={truncated > 0}>
                    <div class="swarm-todo-truncated">{t("swarm.todo.more", { n: truncated })}</div>
                </Show>
                {/* Distinct from "+N more" above, and deliberately so: that is
                    a cap we chose and can count, this is history the backend
                    could not see (it started watching mid-stream, so
                    item-at-a-time entries created earlier were never observed).
                    Showing an incomplete checklist as if it were complete is
                    the failure worth avoiding here. */}
                <Show when={partial}>
                    <div
                        class="swarm-todo-partial"
                        {...tip(
                            t("swarm.todo.partialTip")
                        )}
                    >
                        {t("swarm.todo.partial")}
                    </div>
                </Show>
            </div>
        </Show>
    );
}

/** Status glyphs. Unknown statuses fall through to the pending dot rather than
 *  rendering nothing, so a provider we haven't seen still shows its row. */
const TODO_SIGIL: Record<string, string> = {
    completed: "✓",
    in_progress: "▸",
    pending: "○",
};

function TodoRow({ todo }: { todo: TodoItem }): JSX.Element {
    const status = () => (todo.status in TODO_SIGIL ? todo.status : "pending");
    return (
        <div
            classList={{ "swarm-todo-row": true, [`swarm-todo-row--${status()}`]: true }}
            onContextMenu={(e) => showCopyContextMenu([{ label: t("swarm.copy.todoText"), value: todo.text }], e)}
        >
            <span class="swarm-todo-sigil">{TODO_SIGIL[status()]}</span>
            <span class="swarm-todo-text" {...tip(todo.text)}>
                {todo.text}
            </span>
        </div>
    );
}

function AgentToolBucket({
    rows,
    model,
    parentAgentStatus,
    backgroundBySubagent,
}: {
    rows: ActiveSubagent[];
    model: SwarmViewModel;
    parentAgentStatus: "running" | "idle";
    /** Background tasks keyed by the owning subagent's `tool_use_id`. */
    backgroundBySubagent: Map<string, BackgroundTaskView[]>;
}): JSX.Element {
    return (
        <Show when={rows.length > 0}>
            <div class="swarm-bucket swarm-bucket--agent-tool">
                <div class="swarm-bucket-header">
                    <span class="swarm-bucket-label">{t("swarm.bucket.agentTool")}</span>
                    <span class="swarm-bucket-count">{rows.length}</span>
                </div>
                <For each={rows}>
                    {(sub) => (
                        <SubagentRow
                            sub={sub}
                            model={model}
                            parentAgentStatus={parentAgentStatus}
                            backgroundTasks={sub.tool_use_id ? backgroundBySubagent.get(sub.tool_use_id) : undefined}
                        />
                    )}
                </For>
            </div>
        </Show>
    );
}

function WorkflowBucket({ rows, model }: { rows: WorkflowDispatch[]; model: SwarmViewModel }): JSX.Element {
    return (
        <Show when={rows.length > 0}>
            <div class="swarm-bucket swarm-bucket--workflow">
                <div class="swarm-bucket-header">
                    <span class="swarm-bucket-label">{t("swarm.bucket.workflow")}</span>
                    <span class="swarm-bucket-count">{rows.length}</span>
                </div>
                <For each={rows}>{(group) => <WorkflowDispatchRow group={group} model={model} />}</For>
            </div>
        </Show>
    );
}

// Shell bucket — Phase 1 of SPEC_SWARM_LONG_RUNNING_PROCESS_ROWS_2026_07_20.
// Appended after Agent Tool/Workflow (spec's resolved open question 1):
// those two are semantically-named, agent-level units of work; shells are
// lower-level/mechanical (raw commands), so most-abstract-first reads best.
// No expand-to-feed like the other two buckets — Phase 1 is deliberately
// flat (title + elapsed + stop), matching the "good starting point" scope;
// showing live shell output here is a larger follow-up, not attempted now.
function ShellBucket({ rows }: { rows: ActiveShell[] }): JSX.Element {
    return (
        <Show when={rows.length > 0}>
            <div class="swarm-bucket swarm-bucket--shell">
                <div class="swarm-bucket-header">
                    <span class="swarm-bucket-label">{t("swarm.bucket.shell")}</span>
                    <span class="swarm-bucket-count">{rows.length}</span>
                </div>
                <For each={rows}>{(shell) => <ShellRow shell={shell} />}</For>
            </div>
        </Show>
    );
}

function ShellRow({ shell }: { shell: ActiveShell }): JSX.Element {
    const tick = useTick(1000);
    const elapsed = createMemo(() => {
        tick();
        return formatElapsedClock(Date.now() - shell.started_at);
    });

    const handleStop = (e: MouseEvent) => {
        e.stopPropagation();
        RpcApi.ShellStopCommand(TabRpcClient, { shell_id: shell.shell_id }).catch(() => {
            // best-effort — the exit event (shell_chunk op:"exit") reconciles
            // the active list via scheduleLoadShells either way
        });
    };

    return (
        <div
            class="swarm-shell-row"
            {...tip(shell.cmd)}
            onContextMenu={(e) =>
                showCopyContextMenu(
                    [
                        { label: t("toolchain.detail.copyCommand"), value: shell.cmd },
                        // `title` defaults to `cmd` server-side — only offer it when it's a distinct caller-supplied label.
                        { label: t("drone.copy.title"), value: shell.title !== shell.cmd ? shell.title : null },
                        { label: t("swarm.copy.shellId"), value: shell.shell_id },
                    ],
                    e
                )
            }
        >
            <span class="swarm-shell-title">{shell.title}</span>
            <span class="swarm-shell-elapsed">{elapsed()}</span>
            <IconButton icon="stop" label={t("swarm.shell.stop")} density="compact" class="swarm-shell-stop" onClick={handleStop} />
        </div>
    );
}

// Long-running tool calls — step 4 of
// REPORT_LONGRUNNING_TOOLCALL_AUTODETECT_STATUS_2026_07_26.md §3 ("feed the
// same signal to Swarm"). The gap the other four buckets leave: a `sleep 300`
// or a four-minute build is an ordinary Bash tool call, owned by the CLI rather
// than by srv, so it appeared in that pane's own Activity Dock and nowhere
// else — the fleet view couldn't answer "which agents are sitting on a wait".
//
// Placed last, below Shell/Cron: those are declared, addressable objects with
// their own lifecycle, whereas this bucket is inferred from a running tool
// call. Same most-abstract-first ordering the Shell/Cron comments describe.
//
// Ticks here rather than in the model: promotion is time-based
// (TOOL_PROMOTION_MS), so the list changes with the clock and not only with
// backend events. Keeping the clock dependency in the view leaves
// `buildTree`'s memo free of it.
/**
 * Total child rows under one agent — drives the expand chevron, the
 * collapsed-count badge, and `hasChildren`.
 *
 * Exported and kept as a plain sum so every bucket's contribution is asserted
 * in one place. BOTH reviewers independently caught the same omission on
 * PR #2862: the long-running bucket wasn't in this sum, so an agent whose only
 * activity was a promoted Bash/sleep call reported `hasChildren() === false` —
 * no chevron, collapsed by default, and the children container's
 * `Show when={!collapsed()}` meant the bucket never rendered at all. The
 * feature was invisible in precisely its primary case.
 *
 * A future sixth bucket must be added here too; the test file enumerates each
 * one so forgetting is a failing test rather than an invisible feature.
 */
export function agentChildRowCount(
    node: AgentTreeNode,
    longRunningCount: number,
    backgroundCount = 0,
    supervisorCount = 0
): number {
    return (
        // The Supervisor's recent decisions (swarm-supervisor.tsx), counted
        // for the same reason as todos below.
        supervisorCount +
        // Todos count like any other bucket, and must: this total drives
        // `hasChildren()`, which gates BOTH the expand affordance and the
        // collapse guard that mounts the buckets at all. Omitting them would
        // make an agent whose only activity is a checklist render nothing and
        // offer no way to expand — the exact shape of the PR #2862 regression
        // that `swarm-agent-row.render.test.tsx` exists to pin.
        node.todoRows.length +
        node.agentToolRows.length +
        node.workflowRows.length +
        node.shellRows.length +
        node.cronRows.length +
        longRunningCount +
        // The agent-level Background bucket, already narrowed to the rows
        // still shown (time-based, like longRunningCount). Tasks nested
        // under a subagent need no count of their own: their subagent row
        // is already counted.
        backgroundCount
    );
}

function LongRunningBucket({ rows }: { rows: LongRunningToolRow[] }): JSX.Element {
    return (
        <Show when={rows.length > 0}>
            <div class="swarm-bucket swarm-bucket--longrunning">
                <div class="swarm-bucket-header">
                    <span class="swarm-bucket-label">{t("swarm.bucket.running")}</span>
                    <span class="swarm-bucket-count">{rows.length}</span>
                </div>
                <For each={rows}>{(row) => <LongRunningRow row={row} />}</For>
            </div>
        </Show>
    );
}

function LongRunningRow({ row }: { row: LongRunningToolRow }): JSX.Element {
    const tick = useTick(1000);
    const elapsed = createMemo(() => {
        tick();
        return formatElapsedClock(Date.now() - row.startedAt);
    });
    // Only a whole-command sleep knows its own remaining time (sleep-detect.ts);
    // everything else shows elapsed alone rather than a guess. Clamped at 0 —
    // the process is reaped slightly after its own deadline.
    const remaining = createMemo(() => {
        if (row.sleepMs == null) return "";
        tick();
        return formatTimeLeft(row.startedAt + row.sleepMs - Date.now());
    });
    return (
        <div
            class="swarm-longrunning-row"
            {...tip(row.title)}
            onContextMenu={(e) => showCopyContextMenu([{ label: t("toolchain.detail.copyCommand"), value: row.title }], e)}
        >
            <span class="swarm-longrunning-title">{row.title}</span>
            <span class="swarm-longrunning-elapsed">{elapsed()}</span>
            <Show when={remaining()}>
                <span class="swarm-longrunning-remaining">{remaining()}</span>
            </Show>
        </div>
    );
}

// Cron bucket — Phase 2 of SPEC_SWARM_LONG_RUNNING_PROCESS_ROWS_2026_07_20.
// Appended last (after Shell) — the spec's resolved ordering question is
// most-abstract-first; a recurring scheduled job sits at the same
// "mechanical" tier as a shell, so it's grouped alongside rather than
// interleaved with Agent Tool/Workflow. Flat rows, same shape as
// ShellBucket — no pause/resume/delete action here; Phase 2 is read-only
// visibility, matching the spec's stated row content (no action button).
function CronBucket({ rows }: { rows: ActiveCron[] }): JSX.Element {
    return (
        <Show when={rows.length > 0}>
            <div class="swarm-bucket swarm-bucket--cron">
                <div class="swarm-bucket-header">
                    <span class="swarm-bucket-label">{t("swarm.bucket.cron")}</span>
                    <span class="swarm-bucket-count">{rows.length}</span>
                </div>
                <For each={rows}>{(cron) => <CronRow cron={cron} />}</For>
            </div>
        </Show>
    );
}

function formatLastFired(unixSec: number | null): string {
    if (unixSec == null) return t("swarm.cron.neverFired");
    const deltaMin = Math.floor((Date.now() - unixSec * 1000) / 60_000);
    if (deltaMin < 1) return t("swarm.registration.agoNow");
    if (deltaMin < 60) return t("ageShort.minutes", { n: String(deltaMin) });
    const deltaHr = Math.floor(deltaMin / 60);
    if (deltaHr < 24) return t("ageShort.hours", { n: String(deltaHr) });
    return t("ageShort.days", { n: String(Math.floor(deltaHr / 24)) });
}

/** `last_miss_reason` (backend/cron/mod.rs `FireOutcome::miss_reason`) in a few words. */
const MISS_REASON_KEYS: Record<string, string> = { target_stopped: "swarm.cron.notRunning", target_missing: "swarm.cron.noTarget", expired: "jobsFormat.reason.expired" };

function CronRow({ cron }: { cron: ActiveCron }): JSX.Element {
    // 60s tick — "last fired" doesn't need per-second granularity like a
    // shell's live elapsed counter.
    const tick = useTick(60_000);
    const lastFired = createMemo(() => {
        tick();
        return formatLastFired(cron.last_fired);
    });
    const fireCountLabel = createMemo(() =>
        cron.max_fires != null ? `${cron.fire_count}/${cron.max_fires}` : `${cron.fire_count}`
    );
    // Fires that reached no one don't count above; say so instead of looking healthy.
    const missedLabel = createMemo(() =>
        cron.missed_count
            ? t("swarm.cron.missed", {
                  n: String(cron.missed_count),
                  reason: t(MISS_REASON_KEYS[cron.last_miss_reason ?? ""] ?? "swarm.cron.notDelivered"),
              })
            : ""
    );

    return (
        <div
            class="swarm-cron-row"
            {...tip(`${cron.expression} → ${cron.target}`)}
            onContextMenu={(e) =>
                showCopyContextMenu(
                    [
                        { label: t("swarm.copy.name"), value: cron.name },
                        { label: t("swarm.copy.schedule"), value: cron.expression },
                        { label: t("swarm.copy.targetAgent"), value: cron.target },
                        { label: t("swarm.copy.cronId"), value: cron.id },
                    ],
                    e
                )
            }
        >
            <span class="swarm-cron-name">{cron.name}</span>
            <span class="swarm-cron-expression">{cron.expression}</span>
            <span class="swarm-cron-last-fired">{lastFired()}</span>
            <span class="swarm-cron-fire-count">{fireCountLabel()}</span>
            <Show when={missedLabel()}>
                <span class="swarm-cron-missed" {...tip(cron.last_miss_reason)}>
                    {missedLabel()}
                </span>
            </Show>
            <Tag size="xs" tone={cron.enabled ? "accent" : "neutral"}>
                {cron.enabled ? t("swarm.state.active") : t("swarm.state.paused")}
            </Tag>
        </div>
    );
}

// ── Workflow dispatch row (collapsed by default) ────────────────────────

/**
 * One row for a Workflow-kind `AgentDispatch`. SPEC_AGENT_DISPATCH_SUBAGENT_
 * HIERARCHY_2026_07_17 §7: never one row per member, however many the
 * dispatch has (this session's own crash retro found one workflow run with
 * 1,030+ members). Expanding shows a concatenated activity feed
 * (`DispatchActivityFeed`) instead of nested `SubagentRow`s.
 */
function WorkflowDispatchRow({ group, model }: { group: WorkflowDispatch; model: SwarmViewModel }): JSX.Element {
    // Expand state lives on the ViewModel, not a local signal — see
    // SwarmViewModel._expandedIds for why a local signal here silently
    // collapses on unrelated tree refreshes.
    const expanded = createMemo(() => model.isExpanded(group.dispatchId));
    const activeCount = createMemo(() => group.memberCount - group.membersDone);

    // `group.status === "retired"` here is the pre-existing "every member
    // done" label (SPEC_AGENT_DISPATCH_SUBAGENT_HIERARCHY_2026_07_17) — NOT
    // the same concept as the user-driven Retire action below (SPEC_
    // SUBAGENT_LIVE_RECONCILIATION_AND_RETIRE_2026_07_20 §6), just a
    // same-word coincidence. Retire is only offered once a dispatch is
    // ALREADY (label-)retired — nothing to dismiss on one still running.
    const handleRetire = (e: MouseEvent) => {
        e.stopPropagation();
        // workflowRetireSignal, NOT group.lastEventAt — see that function's
        // doc comment (reagent P1 on PR #2677): lastEventAt is sourced from
        // two different clocks depending on whether this row is currently
        // a placeholder or the real dispatch, so it can't be trusted as a
        // "did anything really change" snapshot across that transition.
        model.retireRow(group.dispatchId, workflowRetireSignal(group));
    };

    // Auto-linger countdown (SPEC_SWARM_ROW_AUTO_LINGER_COUNTDOWN_2026_08_06)
    // — armed by reconcileCountdowns() (swarm-model.ts) once every member is
    // done (AgentDispatch.status === "completed", this row's "retired").
    const countdownTick = useTick(1000);
    const countdownSeconds = createMemo(() => countdownSecondsRemaining(model, group.dispatchId, countdownTick));
    const handleMouseEnter = () => model.pauseCountdown(group.dispatchId);
    const handleMouseLeave = () => model.resumeCountdown(group.dispatchId);

    return (
        <div class={`swarm-workflow-group swarm-workflow-group--${group.status}`}>
            <div
                class="swarm-workflow-header"
                onClick={() => model.toggleDispatchExpanded(group.dispatchId)}
                onMouseEnter={handleMouseEnter}
                onMouseLeave={handleMouseLeave}
                onContextMenu={(e) =>
                    showCopyContextMenu(
                        [
                            { label: t("swarm.copy.name"), value: group.name },
                            { label: t("swarm.copy.workflowId"), value: group.dispatchId },
                        ],
                        e
                    )
                }
                {...tip(group.name)}
            >
                <i class={`fa-solid fa-${expanded() ? "chevron-down" : "chevron-right"} swarm-workflow-expand-icon`} />
                <span class="swarm-workflow-name">{group.name}</span>
                <span class="swarm-workflow-count">
                    {group.status === "active"
                        ? t("swarm.workflow.activeOf", { active: activeCount(), total: group.memberCount })
                        : t("swarm.workflow.retired", { n: group.memberCount })}
                </span>
                <Tag size="xs" tone={group.status === "active" ? "warn" : "neutral"}>
                    {group.status === "active" ? t("swarm.state.active") : t("swarm.state.retired")}
                </Tag>
                <Show when={countdownSeconds() != null}>
                    <span class="swarm-subagent-countdown">{t("swarm.subagent.disappearing", { n: countdownSeconds() })}</span>
                </Show>
                <Show when={group.status === "retired"}>
                    <CloseButton
                        size="sm"
                        label={t("swarm.subagent.retire")}
                        tooltip={false}
                        title={t("swarm.subagent.retire")}
                        class="swarm-subagent-retire"
                        onClick={handleRetire}
                    />
                </Show>
            </div>
            <Show when={expanded()}>
                <DispatchActivityFeed rowKey={group.dispatchId} dispatchId={group.dispatchId} model={model} />
            </Show>
        </div>
    );
}

/**
 * Concatenated activity feed for an expanded Agent Tool or Workflow row —
 * one chronological, member-tagged stream instead of nested member rows,
 * fed by `createDispatchDetail`'s `dispatch:activity` subscription. A solo
 * (Agent Tool) dispatch also backfills history via `GetHistory`; a Workflow
 * dispatch stays live-only (see `createDispatchDetail`'s doc comment for
 * why) — so an empty feed right after expand is expected for a Workflow row
 * and doesn't necessarily mean "no history", hence the kind-neutral copy.
 */
function DispatchActivityFeed({
    rowKey,
    dispatchId,
    model,
    backfillAgentId,
}: {
    /** Cache/expand-state identity for THIS row — must be unique per row.
     *  For a `WorkflowDispatchRow` this is the same as `dispatchId` (a
     *  workflow's own dispatch_id is always 1:1 with its row). For an Agent
     *  Tool row it must NOT be `dispatchId`: an orphaned workflow member (a
     *  real "wf_..." dispatch_id shared by every sibling member still
     *  waiting on a stale/lagging `ListDispatches`) would otherwise collide
     *  every sibling row onto the same cached `DispatchDetail` and the same
     *  expand-state entry (reagent P1 on #2232) — pass a per-agent key like
     *  `agent:${sub.agent_id}` instead, which is always unique. */
    rowKey: string;
    /** The dispatch_id to subscribe to for live `dispatch:activity` events —
     *  the REAL dispatch_id, which may legitimately be shared with sibling
     *  rows (the orphaned-member case above); `backfillAgentId` (below)
     *  scopes both the live feed and the backfill down to one agent when
     *  that's the case. */
    dispatchId: string;
    model: SwarmViewModel;
    /** Pass the row's own single subagent's `agent_id` for an Agent Tool row
     *  (including an orphaned workflow member — see `getDispatchDetail`'s
     *  doc comment in swarm-model.ts); omit for a genuine multi-member
     *  `WorkflowDispatchRow`. */
    backfillAgentId?: string;
}): JSX.Element {
    const detail = model.getDispatchDetail(rowKey, dispatchId, backfillAgentId);
    const entries = detail.entriesAtom;
    // A solo Agent Tool row's feed only ever contains that one agent's own
    // events — tagging every line with the same, unchanging 7-char id is
    // pure noise (2026-08-07: reported as "hex codes on nearly every
    // line"). Only a genuine multi-member Workflow feed (no
    // backfillAgentId — see the doc comment above) actually needs the tag
    // to say which member a line belongs to.
    const showAgentTag = backfillAgentId === undefined;
    return (
        <div class="swarm-dispatch-feed">
            <Show when={entries().length === 0}>
                <div class="swarm-dispatch-feed-empty">{t("swarm.feed.empty")}</div>
            </Show>
            <For each={entries()}>
                {(entry) => <DispatchActivityFeedEntry entry={entry} showAgentTag={showAgentTag} />}
            </For>
        </div>
    );
}

/** One line of a multi-line body, ANSI-colored via `AnsiLine` instead of
 *  dumped as literal escape-sequence text — a subagent's tool call can
 *  capture colorized shell output (e.g. `git diff --color`, a test
 *  reporter) with zero sanitization on the backend
 *  (`subagent_watcher/parse.rs`), unlike the Agent pane's own tool-result
 *  view. Styled inline with the existing `.swarm-subagent-detail-text`
 *  class rather than reusing `TerminalOutput` — that component's bordered
 *  panel chrome doesn't match this feed's compact, unboxed line list. */
function AnsiText(props: { text: string; class?: string }): JSX.Element {
    const lines = createMemo(() => props.text.split("\n"));
    return (
        <div class={props.class}>
            <For each={lines()}>{(line) => <AnsiLine line={line} />}</For>
        </div>
    );
}

export function DispatchActivityFeedEntry({
    entry,
    showAgentTag,
}: {
    entry: DispatchActivityEntry;
    showAgentTag: boolean;
}): JSX.Element {
    const et = entry.event.event_type;
    const [expanded, setExpanded] = createSignal(false);
    const tag = showAgentTag ? <span class="swarm-dispatch-feed-tag">{entry.agentId.substring(0, 7)}</span> : null;

    switch (et.type) {
        case "text":
        case "result":
            return (
                <div class="swarm-dispatch-feed-entry">
                    {tag}
                    <AnsiText class="swarm-subagent-detail-text" text={et.content} />
                </div>
            );
        case "tool_use":
            return (
                <div class="swarm-dispatch-feed-entry">
                    {tag}
                    <div class="swarm-subagent-detail-tool">
                        <div class="swarm-subagent-detail-tool-header" onClick={() => setExpanded(!expanded())}>
                            <i
                                class={`fa-solid fa-${expanded() ? "chevron-down" : "chevron-right"} swarm-subagent-detail-expand-icon`}
                            />
                            <span class="swarm-subagent-detail-tool-name">{et.name}</span>
                        </div>
                        <Show when={expanded()}>
                            <AnsiText class="swarm-subagent-detail-text" text={subagentToolDetail(et.name, et.input)} />
                        </Show>
                    </div>
                </div>
            );
        case "tool_result":
            return (
                <div class="swarm-dispatch-feed-entry">
                    {tag}
                    <div class="swarm-subagent-detail-tool">
                        <div
                            class={`swarm-subagent-detail-tool-header ${et.is_error ? "swarm-subagent-detail-tool-header--error" : ""}`}
                            onClick={() => setExpanded(!expanded())}
                        >
                            <i
                                class={`fa-solid fa-${expanded() ? "chevron-down" : "chevron-right"} swarm-subagent-detail-expand-icon`}
                            />
                            <span>{et.is_error ? t("swarm.subagent.error") : t("swarm.subagent.result")}</span>
                        </div>
                        <Show when={expanded()}>
                            <AnsiText
                                class={`swarm-subagent-detail-text ${et.is_error ? "swarm-subagent-detail-text--error" : ""}`}
                                text={et.preview}
                            />
                        </Show>
                    </div>
                </div>
            );
        case "progress":
            // Not routed through AnsiText: progress output is a short,
            // inline status label next to the spinner icon (never a
            // captured command's stdout/stderr the way text/tool_use/
            // tool_result can be), and AnsiText's per-line <div> would
            // break this row's inline flex layout for no real benefit.
            return (
                <div class="swarm-dispatch-feed-entry">
                    {tag}
                    <div class="swarm-subagent-detail-progress">
                        <i class="fa-solid fa-spinner fa-spin" />
                        <span>{et.output}</span>
                    </div>
                </div>
            );
        default:
            return null;
    }
}

// ── Agent Tool (solo dispatch) row ──────────────────────────────────────

function SubagentRow({
    sub,
    model,
    parentAgentStatus,
    backgroundTasks,
}: {
    sub: ActiveSubagent;
    model: SwarmViewModel;
    parentAgentStatus: "running" | "idle";
    /** Background tasks this subagent launched (swarm-background.ts). */
    backgroundTasks?: BackgroundTaskView[];
}): JSX.Element {
    // Unified with WorkflowDispatchRow onto the same expandedIds/
    // dispatchDetailCache mechanism (SPEC_SWARM_DISPATCH_NAMING_AND_ROW_
    // MODEL_2026_07_19 §4), but keyed by `agent_id`, NOT `dispatch_id`: an
    // orphaned workflow member's `dispatch_id` is a real, possibly-shared
    // "wf_..." id (every sibling still waiting on a stale/lagging
    // `ListDispatches` shares it) — keying expand-state/cache off it would
    // collide every sibling row's expand toggle and cached feed onto the
    // first one (reagent P1 on #2232). `agent_id` is always unique per row.
    const rowKey = createMemo(() => subagentRowKey(sub.agent_id));
    const expanded = createMemo(() => model.isExpanded(rowKey()));
    // See subagentDisplayLabel's doc comment (swarm-model.ts) — as of Phase A
    // this resolves eagerly at dispatch time for the common case; the
    // slug/agent_id fallback chain only matters for the brief window before
    // that resolves (or if it never does).
    const displayLabel = createMemo(() => subagentDisplayLabel(sub));

    const handleToggle = () => {
        const wasExpanded = expanded();
        model.toggleDispatchExpanded(rowKey());
        if (!wasExpanded && !sub.display_name) {
            // Fallback safety net — eager naming (Phase A) should already
            // have resolved this by the time a user gets here, but fire the
            // on-demand call too in case it hasn't (still in flight, or
            // failed). The row's label picks up the name via the
            // subagent:named event (swarm-model.ts), not this call's return.
            requestSubagentName(sub.agent_id);
        }
    };

    const displayStatus = createMemo(() => subagentDisplayStatus(sub, parentAgentStatus));

    // Row/group dimming must track the same effective status as the chip
    // (reagent P2 on #2134) — otherwise a client-side "interrupted" backstop
    // shows the new chip/dot but the row stays full-opacity, since only a
    // backend-confirmed sub.status === "abandoned" would dim it directly.
    const dimVariant = createMemo(() => {
        const status = displayStatus();
        if (status === "interrupted") return "abandoned";
        if (status === "idle") return "completed";
        return "active";
    });

    // Retire (SPEC_SUBAGENT_LIVE_RECONCILIATION_AND_RETIRE_2026_07_20 §6):
    // only a terminal-status row has anything to dismiss — a still-"working"
    // row is legitimately in progress, nothing to retire yet.
    const canRetire = createMemo(() => displayStatus() === "idle" || displayStatus() === "interrupted");
    const handleRetire = (e: MouseEvent) => {
        e.stopPropagation();
        model.retireRow(rowKey(), sub.last_event_at);
    };

    // Auto-linger countdown (SPEC_SWARM_ROW_AUTO_LINGER_COUNTDOWN_2026_08_06)
    // — only ever armed for a clean "idle" terminal by reconcileCountdowns()
    // (swarm-model.ts), never "interrupted", so no separate check needed
    // here beyond reading whatever's actually in countdownStateAtom.
    const countdownTick = useTick(1000);
    const countdownSeconds = createMemo(() => countdownSecondsRemaining(model, rowKey(), countdownTick));
    const handleMouseEnter = () => model.pauseCountdown(rowKey());
    const handleMouseLeave = () => model.resumeCountdown(rowKey());

    // Shown whether or not the row is expanded: what a subagent left running
    // is the thing to see at a glance, and it outlives the subagent's turn.
    const visibleBackground = createMemo(() => {
        countdownTick();
        return visibleBackgroundTasks(backgroundTasks ?? [], Date.now());
    });

    return (
        <div class={`swarm-subagent-group swarm-subagent-group--${dimVariant()}`}>
            <div
                class={`swarm-subagent-row swarm-subagent-row--${dimVariant()}`}
                onClick={handleToggle}
                onMouseEnter={handleMouseEnter}
                onMouseLeave={handleMouseLeave}
                onContextMenu={(e) =>
                    showCopyContextMenu(
                        [
                            { label: t("swarm.copy.name"), value: displayLabel() },
                            // Already inside the label when there's no display_name — only offer it as its own entry when distinct.
                            { label: t("swarm.copy.slug"), value: sub.slug && sub.slug !== displayLabel() ? sub.slug : null },
                            { label: t("swarm.copy.agentId"), value: sub.agent_id },
                        ],
                        e
                    )
                }
                {...tip(displayLabel())}
            >
                <i class={`fa-solid fa-${expanded() ? "chevron-down" : "chevron-right"} swarm-subagent-expand-icon`} />
                <span class="swarm-subagent-slug">{displayLabel()}</span>
                <AgentStatusChip status={displayStatus()} />
                <Show when={countdownSeconds() != null}>
                    <span class="swarm-subagent-countdown">{t("swarm.subagent.disappearing", { n: countdownSeconds() })}</span>
                </Show>
                <Show when={canRetire()}>
                    <CloseButton
                        size="sm"
                        label={t("swarm.subagent.retire")}
                        tooltip={false}
                        title={t("swarm.subagent.retire")}
                        class="swarm-subagent-retire"
                        onClick={handleRetire}
                    />
                </Show>
            </div>
            <SubagentBackgroundTasks tasks={visibleBackground()} />
            <Show when={expanded()}>
                <DispatchActivityFeed
                    rowKey={rowKey()}
                    dispatchId={sub.dispatch_id}
                    model={model}
                    backfillAgentId={sub.agent_id}
                />
            </Show>
        </div>
    );
}

export { AgentStatusChip, chipStatus } from "./swarm-status-chip";
