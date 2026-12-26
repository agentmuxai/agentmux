// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The two parts of an agent's Swarm card: its header row (select, chevron, name, marks, chip) and the lines under it. */

import { Show, type Accessor, type JSX } from "solid-js";
import { MessagesUnreadChip } from "@/app/block/MessagesUnreadChip";
import { UnseenTurnsDot } from "@/app/block/UnseenTurnsDot";
import { Tag } from "@/app/element/ui/Tag";
import { t } from "@/app/i18n/i18n";
import { tip } from "@/app/element/tip";
import { HeldTaskChip } from "@/app/view/kanban/kanban-held";
import { formatCompactNumber } from "@/util/format-count";
import { awaitsBrowserAnswer, formatLineAge, isAwaitingUser, isMutedLine, lineAt, swarmLineTooltip, type SwarmLine } from "@/app/store/swarm-line";
import type { AgentUnavailable } from "@/app/store/agent-unavailable";
import { DESIRED_META_KEY } from "@/app/view/agent/unavailable/agent-unavailable";
import { projectUnavailable } from "@/app/view/agent/unavailable/unavailable-projection";
import type { AgentDisplayStatus } from "./swarm-display-status";
import { Highlight } from "./swarm-filter-bar";
import { highlightWords } from "./swarm-filter-state";
import { lastActiveTitle } from "./swarm-last-active";
import type { LongRunningToolRow } from "./swarm-longrunning";
import type { AgentTreeNode, SwarmViewModel } from "./swarm-model";
import { localProviderUnknown, SwarmProviderIcon } from "./swarm-provider-icon";
import { PrivacyChip } from "@/app/view/agent/components/PrivacyChip";
import { SpendChip } from "@/app/view/agent/components/SpendChip";
import { BuildSlotNote, LongToolNote, RowStateNotes, UnavailableChip } from "./swarm-row-notes";
import { RegistrationBadge, type RegistrationFlag } from "./swarm-row-registration";
import type { ModelFacts } from "@/app/agent-model/model-tag";
import { SwarmModelTag } from "./swarm-model-tag";
import { GateChip } from "./swarm-gate-chip";
import { QuietNote } from "./swarm-quiet-note";
import { SwarmSeatBadge } from "./swarm-seats";
import { AgentStatusChip } from "./swarm-status-chip";
import { setSupervisorMode, SupervisorChip } from "./swarm-supervisor";
import { CheckNowButton } from "./swarm-check-limits";

const fmtCtx = formatCompactNumber;

/** The row's line, with how old it is once the agent's own line has gone stale (it counts on with the row's tick). */
function LineText(props: { line: SwarmLine; words: readonly string[]; now: number }): JSX.Element {
    return (
        <>
            <Highlight text={props.line.text} words={props.words} />
            <Show when={lineAt(props.line, props.now).stale && props.line.setAt}>
                {(setAt) => <span class="swarm-activity-age"> · {formatLineAge(props.now - setAt())}</span>}
            </Show>
        </>
    );
}

type AgentCardHeadProps = {
    node: Accessor<AgentTreeNode>;
    model: SwarmViewModel;
    blockMeta: Accessor<Block["meta"] | undefined>;
    collapsed: Accessor<boolean>;
    hasChildren: Accessor<boolean>;
    totalRows: Accessor<number>;
    isParked: () => boolean;
    lastActive: Accessor<number | null>;
    lastActiveText: Accessor<string>;
    longRunningRows: Accessor<LongRunningToolRow[]>;
    registrationFlag: Accessor<RegistrationFlag | undefined>;
    unavailable: Accessor<AgentUnavailable | null>;
    displayStatus: Accessor<AgentDisplayStatus>;
    rowNow: () => number;
    /** What the runtime says the agent is running; with none there is no model chip (#49688). */
    modelFacts?: Accessor<ModelFacts | null>;
    /** The fleet-selection checkbox, drawn for a block that has an id. */
    selectBox: JSX.Element;
    /** Opens the agent's initiatives under the card's lines. */
    onInitiatives?: () => void;
};

/** Who an agent is, and the chips for what it is: its seat and the model it runs, flowing on the row's own line
 *  (#49688). One group, so a chip moves to the next line only when the row runs out of room. */
function AgentCardChips(props: {
    name: string;
    words: readonly string[];
    meta: Block["meta"] | undefined;
    modelFacts?: Accessor<ModelFacts | null>;
}): JSX.Element {
    return (
        <span class="swarm-row-chips">
            <span class="swarm-agent-label">
                <Highlight text={props.name} words={props.words} />
            </span>
            <SwarmSeatBadge meta={props.meta} />
            <Show when={props.modelFacts?.()}>{(facts) => <SwarmModelTag facts={facts} />}</Show>
        </span>
    );
}

/** The agent's state at the row's end: its status chip, or why it can't start a turn, with the button that
 *  checks a lifted limit. */
function AgentCardState(props: {
    unavailable: AgentUnavailable | null;
    displayStatus: AgentDisplayStatus;
    meta: Block["meta"] | undefined;
    agentStatus: AgentTreeNode["agentStatus"];
    blockId: string | null;
    now: () => number;
    /** The row's long-running calls, so the status chip reuses them instead of classifying the transcript again. */
    longRunningRows: Accessor<LongRunningToolRow[]>;
}): JSX.Element {
    return (
        <Show
            when={props.unavailable}
            fallback={
                <AgentStatusChip
                    status={props.displayStatus}
                    awaitingUser={isAwaitingUser(props.meta, props.agentStatus)}
                    browserRequest={awaitsBrowserAnswer(props.meta, props.agentStatus)}
                    stopped={props.meta?.[DESIRED_META_KEY] === "stopped"}
                    blockId={props.blockId}
                    rows={props.longRunningRows}
                />
            }
        >
            {(u) => (
                <>
                    <UnavailableChip unavailable={u()} now={props.now} />
                    <Show when={u().reason === "limited" && !u().routeCredits && !u().providerBusy && props.blockId}>
                        {(blockId) => <CheckNowButton blockId={blockId()} />}
                    </Show>
                </>
            )}
        </Show>
    );
}

/** The header row of the card. */
export function AgentCardHead(props: AgentCardHeadProps): JSX.Element {
    const { node, model, blockMeta, collapsed, hasChildren, totalRows, isParked, lastActive, lastActiveText, longRunningRows, rowNow } = props;
    return (
        <div class="swarm-agent-row">
            {/* Fleet control selection (SPEC_MULTI_AGENT_FLEET_CONTROL_
                2026_08_20.md) — only a block with a real blockId can be
                a bulk-action target. stopPropagation so checking it
                doesn't also focus the card's own agent pane. */}
            <Show when={node().blockId} fallback={<span class="swarm-agent-select-spacer" />}>
                {props.selectBox}
            </Show>
            {/* Chevron only when there's a subtree to collapse; a
                fixed-width spacer otherwise so labels stay aligned
                across rows with and without children. Its own click
                handler now that the enclosing card's click focuses
                the agent's pane instead of toggling collapse
                (SPEC_SWARM_ROW_AGENT_COLOR_AND_SELECT_TO_FOCUS_2026_09_25.md
                §2.3) — stopPropagation so collapsing doesn't also
                move focus. */}
            <Show
                when={hasChildren()}
                fallback={<span class="swarm-agent-expand-spacer" />}
            >
                <i
                    class={`fa-solid fa-${collapsed() ? "chevron-right" : "chevron-down"} swarm-agent-expand-icon`}
                    onClick={(e) => {
                        e.stopPropagation();
                        if (node().blockId) model.toggleAgentCollapsed(node().blockId);
                    }}
                />
            </Show>
            <span class="swarm-agent-icon">
                <SwarmProviderIcon provider={node().agentProvider} meta={blockMeta()} unknownTitle={localProviderUnknown()} />
            </span>
            <AgentCardChips
                name={node().agentName}
                words={highlightWords(model, "name")}
                meta={blockMeta()}
                modelFacts={props.modelFacts}
            />
            {/* Running with no pane (closing its pane, tab or window parked it): the same
                mark My Agents puts on its row; a click on the row opens its pane. */}
            <Show when={isParked()}>
                <span class="swarm-nopane-slot">
                    <Tag tone="ok" title={t("swarm.card.noPaneTip")}>
                        {t("swarm.card.noPane")}
                    </Tag>
                </span>
            </Show>
            {/* Turns this agent didn't get from you that finished
                unseen: the same mark as its pane header (UnseenTurnsDot). */}
            <Show when={node().blockId}>{(blockId) => <UnseenTurnsDot blockId={blockId()} />}</Show>
            {/* Messages in its panel you have not seen: the number its header button shows. */}
            <Show when={node().blockId}>{(blockId) => <MessagesUnreadChip blockId={blockId()} />}</Show>
            {/* The turn gate: marked (an agent a message could not prove reached), or an agent whose own tools it does not hold. */}
            <Show when={node().blockId}>{(blockId) => <GateChip blockId={blockId()} provider={node().agentProvider} />}</Show>
            <Show when={collapsed() && hasChildren()}>
                <span class="swarm-agent-collapsed-count">{totalRows()}</span>
            </Show>
            <Show when={node().contextTokens != null}>
                <span class="swarm-ctx-size">{fmtCtx(node().contextTokens!)}</span>
            </Show>
            <Show when={lastActiveText()}>
                <span class="swarm-last-active" {...tip(lastActiveTitle(lastActive()))}>
                    {lastActiveText()}
                </span>
            </Show>
            <LongToolNote rows={longRunningRows} live={() => node().agentStatus === "running"} now={rowNow} />
            <BuildSlotNote blockId={node().blockId} now={rowNow} />
            <RowStateNotes meta={blockMeta()} />
            <RegistrationBadge flag={props.registrationFlag} />
            <AgentCardState
                unavailable={props.unavailable()}
                displayStatus={props.displayStatus()}
                meta={blockMeta()}
                agentStatus={node().agentStatus}
                blockId={node().blockId}
                now={rowNow}
                longRunningRows={longRunningRows}
            />
            <QuietNote meta={blockMeta()} now={rowNow} />
            <Show when={node().blockId}>
                {(blockId) => (
                    <SupervisorChip
                        meta={blockMeta()}
                        live={node().agentStatus === "running"}
                        onSet={(mode) => setSupervisorMode(blockId(), mode)}
                        onInitiatives={props.onInitiatives}
                    />
                )}
            </Show>
        </div>
    );
}

type AgentCardLinesProps = {
    node: Accessor<AgentTreeNode>;
    model: SwarmViewModel;
    unavailable: Accessor<AgentUnavailable | null>;
    summaryFlash: Accessor<boolean>;
    blockMeta: Accessor<Block["meta"] | undefined>;
    rowNow: () => number;
};

/** The lines under the header: the tags line (a known model), the summary, the Kanban task the agent is on, and the call in flight. */
export function AgentCardLines(props: AgentCardLinesProps): JSX.Element {
    const { node, unavailable, rowNow } = props;
    return (
        <>
            {/* Never empty: the generated title, or a fallback shown muted
                with a tooltip saying it is one (store/swarm-line.ts). */}
            <div
                classList={{
                    "swarm-activity-summary": true,
                    "swarm-activity-summary--flash": props.summaryFlash(),
                    "swarm-activity-summary--fallback": isMutedLine(node().line, rowNow()) || unavailable() !== null,
                }}
                {...tip(unavailable() ? projectUnavailable(unavailable()!, rowNow()).tooltip : swarmLineTooltip(node().line, rowNow()))}
            >
                {/* An agent that can't start a turn says so ahead of any title. Read from the
                    row's tick, like the chip, so the words go when the reset passes. */}
                {unavailable() ? (
                    projectUnavailable(unavailable()!, rowNow()).line
                ) : (
                    <LineText line={node().line} words={highlightWords(props.model, "work")} now={rowNow()} />
                )}
            </div>
            {/* The Kanban task this agent is on, which opens it on the Kanban pane (SPEC_WARDEN_KANBAN_2026_10_20.md §6.14). */}
            <Show when={node().blockId}>{(blockId) => <HeldTaskChip blockId={blockId()} />}</Show>
            {/* What an agent on a model route has used today against its cap: on a line of its own, since the header has no room for it. */}
            <SpendChip meta={props.blockMeta()} now={rowNow} blockId={node().blockId} agentName={node().agentName} />
            {/* "Limited" on an agent whose provider or route the person trusts less; nothing for any other. */}
            <PrivacyChip provider={node().agentProvider} meta={props.blockMeta()} />
            {/* The literal call in flight, next to the Haiku paraphrase
                above it. Deliberately OUTSIDE the collapsed() guard: it is
                one line, it is the most perishable thing on the card, and
                a collapsed agent is exactly when you want to know what it
                is doing without expanding it. */}
            <Show when={node().currentTool}>
                <div class="swarm-current-tool">
                    <i class="fa-solid fa-bolt swarm-current-tool-icon" />
                    <span class="swarm-current-tool-name">{node().currentTool}</span>
                </div>
            </Show>
        </>
    );
}
