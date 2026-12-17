// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// One tile of the My agents list: the agent's logo, name, state and badges, its account, preview and times,
// and the chevron that opens its panel. Split out of MyAgentsList.tsx (#13044 S6); the panel under it is
// MyAgentsRowPanel.tsx.

import { Tooltip } from "@/app/element/tooltip";
import { Button, IconButton, Tag } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { hasProcess } from "@/app/store/agent-runtime";
import { DualProviderLogo } from "@/element/DualProviderLogo";
import { ProviderLogo } from "@/element/ProviderLogo";
import type { RecentSessionRow } from "@/types/rpc/RecentSessionRow";
import { formatTimeAgo } from "@/util/format-time";
import { parseRuntimeKind } from "@/util/runtime-kind";
import clsx from "clsx";
import { Show, type Accessor, type JSX } from "solid-js";
import { seatReportsLine, seatTooltipLine } from "../../../agent-model/seat-format";
import { SeatSpecialty, SeatTag } from "../../../agent-model/seat-tag";
import { retiredProviderReason, supersededProvider } from "../providers/retired-providers";
import { iconInputForHarness } from "../pane-icon-input";
import { runtimeModelFacts } from "../icon-facts";
import { RemovedHarnessActions } from "./RemovedHarnessActions";
import { AgentRuntimeChip } from "./AgentRuntimeChip";
import { handoverDetail, handoverLabel } from "./my-agents-computer";
import { noPreviewText } from "./my-agents-list-text";
import type { MyAgentsListProps } from "./MyAgentsList";
import { RuntimeBadge } from "./RuntimeBadge";
import { VaultRowAsks } from "./vault-request-card/vault-row-asks";

export interface MyAgentsRowProps {
    row: RecentSessionRow;
    list: MyAgentsListProps;
    now: Accessor<number>;
    isExpanded: () => boolean;
    onToggle: () => void;
    tileRef: (el: HTMLLIElement) => void;
}

interface RowState {
    props: MyAgentsRowProps;
    row: RecentSessionRow;
    list: MyAgentsListProps;
    isActive: () => boolean;
    noPane: () => boolean;
    openWhere: () => string;
}

function createRowState(props: MyAgentsRowProps): RowState {
    const row = props.row;
    const list = props.list;
    const isActive = () => (list.openDefinitions?.() ?? new Map()).has(row.definition_id);
    const noPane = () => {
        const runtime = list.runtimeOf?.(row.definition_id);
        return !!runtime && hasProcess(runtime.state) && !isActive();
    };

    // The tile is the `<li>` (the grid item): it owns the border,
    // background and hover, so the chevron and the panels are placed
    // against the box the user sees. See
    // docs/reports/REPORT_MY_AGENTS_TILE_ACTIONS_ALIGNMENT_2026_10_05.md.
    const openWhere = () => list.openLocations?.().get(row.definition_id)?.label ?? "open in another pane";
    return { props, row, list, isActive, noPane, openWhere };
}

export const MyAgentsRow = (props: MyAgentsRowProps): JSX.Element => {
    const s = createRowState(props);
    const { row } = s;
    const runtime = () => s.list.runtimeOf?.(row.definition_id);

    return (
        <li
            ref={props.tileRef}
            class="agent-recent-sessions-row"
            classList={{
                "is-expanded": props.isExpanded(),
                "agent-recent-sessions-row--active": s.isActive(),
                "agent-recent-sessions-row--no-pane": s.noPane(),
            }}
            data-definition-id={row.definition_id}
        >
            <Show
                when={iconInputForHarness(
                    runtime()?.provider || row.provider,
                    runtimeModelFacts(runtime()),
                    row.model_vendor_base_url
                )}
                fallback={<ProviderLogo provider={row.provider} size={40} class="agent-recent-sessions-icon" />}
            >
                {(input) => (
                    <DualProviderLogo
                        harness={input().harness}
                        vendor={input().vendor}
                        vendorLabel={input().modelText}
                        size={40}
                        class="agent-recent-sessions-icon"
                    />
                )}
            </Show>
            <span class="agent-recent-sessions-body">
                <span class="agent-recent-sessions-line1">
                    <RowEntry s={s} />
                    <RowBadges s={s} />
                </span>
                <RowDetails s={s} />
            </span>
            <RowTimestamps s={s} />
            <RowChevron s={s} />
        </li>
    );
};

/** The one control that opens the agent. */
function RowEntry({ s }: { s: RowState }) {
    const { row, props } = s;
    return (
        <>
            {/* The one control that opens the agent. Its ::after
                                                covers the whole tile (the "stretched button"
                                                pattern), so a click anywhere on the tile opens it
                                                while the text stays plain text and the chevron
                                                stays a separate control: nested buttons are not
                                                valid HTML. */}
            <Button
                variant="row"
                density="compact"
                class="agent-recent-sessions-entry"
                onClick={() => props.onToggle()}
                aria-expanded={props.isExpanded()}
                aria-label={row.instance_name || row.definition_name}
                data-testid="agent-my-agents-entry"
            >
                <span class="agent-recent-sessions-name">{row.instance_name || row.definition_name}</span>
            </Button>
        </>
    );
}

/** What sits after the name on the first line: the runtime chip, no-pane tag, active badge, runtime and seat badges. */
function RowBadges({ s }: { s: RowState }) {
    const { row, list } = s;
    return (
        <>
            <Show when={list.runtimeOf?.(row.definition_id)}>
                {(runtime) => (
                    <AgentRuntimeChip state={runtime().state} detail={runtime().detail} blocked={runtime().blocked} />
                )}
            </Show>
            <Show when={retiredProviderReason(row.provider)}>
                {(why) => (
                    <Tag tone="warn" detail={why()}>
                        {t("agentCard.unavailable")}
                    </Tag>
                )}
            </Show>
            {/* Where it runs: an agent that went to another computer says where (and does not claim to run here); one that
                is here names this computer once another is on the LAN. */}
            <Show
                when={row.handover}
                fallback={
                    <Show when={list.computerName?.()}>
                        {(name) => (
                            <Tag class="agent-computer-tag" detail={t("agentCard.runsOnDetail", { computer: name() })}>
                                {name()}
                            </Tag>
                        )}
                    </Show>
                }
            >
                {(h) => (
                    <Tag class="agent-moved-tag" tone="warn" detail={handoverDetail(h())}>
                        {handoverLabel(h())}
                    </Tag>
                )}
            </Show>
            {/* An agent that moved here with a model route whose key this computer's Vault lacks: it takes the route when the key lands. */}
            <Show when={row.needs_key}>
                {(key) => (
                    <Tag class="agent-needs-key-tag" tone="warn" detail={t("agentCard.needsKeyDetail", { key: key() })}>
                        {t("agentCard.needsKey")}
                    </Tag>
                )}
            </Show>
            <Show when={s.noPane()}>
                <Tag class="agent-no-pane-tag">{t("myAgentsList.noPane")}</Tag>
            </Show>
            <Show when={s.isActive()}>
                <Tooltip
                    content={s.openWhere().charAt(0).toUpperCase() + s.openWhere().slice(1)}
                    divClassName="agent-active-badge-anchor"
                >
                    <span class="agent-active-badge" aria-label={t("myAgentsList.active")} />
                </Tooltip>
            </Show>
            <Show when={parseRuntimeKind(row.agent_type) !== undefined}>
                {/* size="tag" — same NATIVE/CONTAINER wording + white/
                                                    yellow styling as AgentComposerStrip's runtime
                                                    tag, so the badge reads as one consistent
                                                    vocabulary instead of two ("Container" here vs.
                                                    "CONTAINER" in the pane the row launches into). */}
                <RuntimeBadge runtime={row.agent_type} size="tag" />
            </Show>
            <Show when={row.seat}>
                {(seat) => (
                    <>
                        <SeatTag class="agent-seat-badge" seat={seat()} title={seatTooltipLine(seat())} />
                        <SeatSpecialty class="agent-seat-specialty" seat={seat()} />
                    </>
                )}
            </Show>
        </>
    );
}

/** The lines under the first: the account, the seat, the preview, the Vault asks and the message count. */
function RowDetails({ s }: { s: RowState }) {
    const { row, list } = s;
    return (
        <>
            {/* Own line, not squeezed onto line1 via flex:1 next to
                                            the name — the account is as important as the name
                                            itself for a user managing multiple accounts, and
                                            needs reliable space rather than competing ellipsis
                                            with it. See
                                            docs/reports/REPORT_AGENT_PICKER_FIELD_ORDER_SORT_AND_DATA_GAPS_AUDIT_2026_08_24.md §2. */}
            {/* "No auth", or the bound account; empty (so no line) when
                                            the backend could not tell
                                            (SPEC_MY_AGENTS_TILES_AUTH_AND_HISTORY_2026_10_03.md §5.2). */}
            <Show when={row.identity_name}>
                <span class="agent-recent-sessions-account">{row.identity_name}</span>
            </Show>
            <Show when={row.seat}>
                {(seat) => (
                    <span class="agent-recent-sessions-seat" data-testid="agent-my-agents-seat-line">
                        {seatReportsLine(seat())}
                    </span>
                )}
            </Show>
            <Show when={retiredProviderReason(row.provider)}>
                {(why) => (
                    <span
                        class="agent-recent-sessions-preview agent-recent-sessions-preview--unavailable"
                        data-testid="agent-my-agents-unavailable-why"
                    >
                        {why()}
                    </span>
                )}
            </Show>
            <Show when={retiredProviderReason(row.provider)}>
                <RemovedHarnessActions agentId={row.definition_id} name={row.instance_name || row.definition_name} />
            </Show>
            <Show when={supersededProvider(row.provider)}>
                {(replacedBy) => <RemovedHarnessActions agentId={row.definition_id} name={row.instance_name || row.definition_name} replacedBy={replacedBy()} />}
            </Show>
            <Show
                when={row.preview}
                fallback={
                    <span class="agent-recent-sessions-preview agent-recent-sessions-preview--empty">
                        {noPreviewText(row)}
                    </span>
                }
            >
                <span class="agent-recent-sessions-preview">{row.preview}</span>
            </Show>
            <VaultRowAsks agent={s.noPane() ? list.runtimeOf?.(row.definition_id)?.agent_id : undefined} />
            <Show when={row.node_count > 0}>
                <span class="agent-recent-sessions-line3">
                    <span class="agent-recent-sessions-nodes">
                        {t("myAgentsList.messages", { count: row.node_count })}
                    </span>
                </span>
            </Show>
        </>
    );
}

/** Footer row: the timestamps and the chevron share one row at
 *  the bottom of the tile. Most-relevant-first, not
 *  chronological (Created → Launch → Active): a picker exists to
 *  answer "what did I last touch," which is Last Active (or Last
 *  Launch if never active) — not when the agent was originally
 *  created, which is the least actionable fact on the row. See
 *  docs/reports/REPORT_AGENT_PICKER_FIELD_ORDER_SORT_AND_DATA_GAPS_AUDIT_2026_08_24.md §2. */
function RowTimestamps({ s }: { s: RowState }) {
    const { row, props } = s;
    return (
        <span class="agent-recent-sessions-timestamps">
            <Show when={row.has_snapshot && row.started_at > 0 && row.last_active_at > row.started_at}>
                <span class="agent-recent-sessions-ts">
                    <span class="agent-recent-sessions-ts-label">{t("myAgentsList.lastActive")}</span>
                    <span class="agent-recent-sessions-ts-value">{formatTimeAgo(row.last_active_at, props.now())}</span>
                </span>
            </Show>
            <Show when={row.started_at > 0}>
                <span class="agent-recent-sessions-ts">
                    <span class="agent-recent-sessions-ts-label">{t("myAgentsList.lastLaunch")}</span>
                    <span class="agent-recent-sessions-ts-value">{formatTimeAgo(row.started_at, props.now())}</span>
                </span>
            </Show>
            <Show when={row.agent_created_at > 0}>
                <span class="agent-recent-sessions-ts">
                    <span class="agent-recent-sessions-ts-label">{t("myAgentsList.created")}</span>
                    <span class="agent-recent-sessions-ts-value">
                        {formatTimeAgo(row.agent_created_at, props.now())}
                    </span>
                </span>
            </Show>
        </span>
    );
}

/** Row actions menu toggle. A sibling of the entry button, not
 *  nested inside it (nested buttons are invalid HTML). See
 *  docs/specs/SPEC_AGENT_DELETE_2026_09_16.md §4.1. */
function RowChevron({ s }: { s: RowState }) {
    const { row, props } = s;
    return (
        <IconButton
            icon="chevron-down"
            label={t("myAgentsList.actionsFor", { name: row.instance_name || row.definition_name })}
            tooltip={false}
            density="compact"
            class={clsx("agent-recent-sessions-menu-toggle", props.isExpanded() && "is-open")}
            aria-expanded={props.isExpanded()}
            onClick={(e) => {
                e.stopPropagation();
                props.onToggle();
            }}
            data-testid="agent-my-agents-menu-toggle"
        />
    );
}
