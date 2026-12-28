// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Swarm Supervisor on an agent row: the chip that shows and sets the mode,
 * and the bucket of its recent decisions.
 * docs/specs/SPEC_SWARM_SUPERVISOR_2026_10_16.md §3.8.
 */

import { Tag } from "@/app/element/ui/Tag";
import clsx from "clsx";
import { createMemo, createSignal, For, onCleanup, Show, type JSX } from "solid-js";
import { Button, openMenuAt, type UiTone } from "@/app/element/ui";
import { settingsAtom } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import {
    MODE_DESCRIPTIONS,
    MODE_LABELS,
    readInitiativeSummary,
    readSupervisorState,
    supervisorChipDetail,
    supervisorEnabled,
    supervisorModeInForce,
    supervisorSupported,
    SUPERVISOR_MODES,
    SUPERVISOR_OFF_REASON,
    SUPERVISOR_SETTINGS_LABEL,
} from "@/app/store/supervisor";
import { t } from "@/app/i18n/i18n";
import { accountLabel, loadAccounts, subscribeAccountChanges } from "@/app/view/identity/identity-model";
import { openSettingsAt } from "@/app/view/settings/open-settings";
import { looksPausedLine } from "./swarm-initiatives";
import type { SupervisorDecision } from "@/types/rpc/SupervisorDecision";
import type { SupervisorMode } from "@/types/rpc/SupervisorMode";
import type { SupervisorState } from "@/types/rpc/SupervisorState";
import { tip } from "@/app/element/tip";

type Meta = Record<string, unknown> | undefined;

/**
 * The mode menu: a row per mode (its name, then what it does on a muted line below), a divider, and "Supervisor settings…",
 * which opens the Settings pane at the Supervisor section and is always offered (it is the way to turn the Supervisor
 * on). `current` checks the agent's own mode; null is a menu for a selection, where none is checked. While the
 * Supervisor is switched off, Steady and Drive can't be chosen (srv refuses them too; Off is always offered).
 */
export function supervisorMenuItems(
    current: SupervisorMode | null,
    pick: (mode: SupervisorMode) => void,
    enabled = true,
    initiatives?: () => void
): ContextMenuItem[] {
    return [
        ...SUPERVISOR_MODES.map((mode) => ({
            label: MODE_LABELS[mode],
            description: MODE_DESCRIPTIONS[mode],
            ...(current === null ? {} : { type: "radio" as const, checked: mode === current }),
            enabled: enabled || mode === "off",
            click: () => pick(mode),
        })),
        { type: "separator" as const },
        ...(initiatives ? [{ label: t("swarm.initiatives.menu"), icon: "bullseye", click: initiatives }] : []),
        { label: SUPERVISOR_SETTINGS_LABEL, icon: "gear", click: () => void openSettingsAt("supervisor") },
    ];
}

/** The lines above the mode menu's rows: what it sets, and once (not per row) why some rows are off. */
export function supervisorMenuHeader(enabled: boolean, forWhom = ""): string[] {
    const title = forWhom ? t("swarm.supervisor.menuTitleFor", { who: forWhom }) : t("swarm.supervisor.menuTitle");
    return enabled ? [title] : [title, SUPERVISOR_OFF_REASON];
}

/** A time of day as the person's clock writes it. */
const clockTime = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

/**
 * The chip's tooltip: the mode, what it does, and the last decision. Switched off: that, first, and for an agent set to
 * Steady or Drive what it is set to, which applies again when the Supervisor is turned on. `account` is what Connectors
 * calls the account whose sign-in judged, or would read the conversation (`state.judge_account`).
 */
export function supervisorChipTitle(mode: SupervisorMode, state: SupervisorState | null, enabled = true, account?: string): string {
    if (!enabled) {
        const lines = [t("swarm.supervisor.chipOff")];
        if (mode !== "off") lines.push(t("swarm.supervisor.chipOffMode", { mode: MODE_LABELS[mode] }));
        lines.push(t("swarm.supervisor.chipMenu"));
        return lines.join("\n");
    }
    const lines = [t("swarm.supervisor.modeLine", { mode: MODE_LABELS[mode] }), MODE_DESCRIPTIONS[mode]];
    if (mode !== "off" && state?.reason) lines.push(state.reason);
    if (mode !== "off" && state?.judge) lines.push(t("swarm.supervisor.judgedBy", { judge: state.judge }));
    if (mode !== "off" && account) lines.push(t("swarm.supervisor.judgeAccount", { account }));
    if (mode !== "off" && state?.look_at_ms) lines.push(t("swarm.supervisor.looksAgain", { time: clockTime(state.look_at_ms) }));
    lines.push(t("swarm.supervisor.clickToChange"));
    return lines.join("\n");
}

/**
 * The Supervisor button on an agent's row, whatever its harness: an icon whose colour says the state (the words are
 * `SupervisorWords`, on the row's line). Clicking opens the mode menu; a refusal shows as the tooltip.
 */
export function SupervisorChip(props: {
    meta: Meta;
    live: boolean;
    onSet: (mode: SupervisorMode) => Promise<string | null>;
    /** Opens the agent's initiatives in its card; with none the menu has no entry for them. */
    onInitiatives?: () => void;
}): JSX.Element {
    const mode = createMemo(() => supervisorModeInForce(props.meta));
    const state = createMemo(() => readSupervisorState(props.meta));
    const detail = createMemo(() => supervisorChipDetail(state(), mode(), props.live));
    const aims = createMemo(() => readInitiativeSummary(props.meta));
    const aimsTitle = () => {
        const a = aims();
        if (!a || !on()) return "";
        const paused = a.paused ? `\n${looksPausedLine(a.paused)}` : "";
        const what = a.slipped || a.stopped ? `${t("swarm.initiatives.title")}: ${initiativeWords(a)}` : initiativeWords(a);
        return `\n${what}${paused}`;
    };
    const [error, setError] = createSignal<string | null>(null);
    // The pane keeps the account's id alone; its name is read here, from the accounts the app holds.
    const [accounts, setAccounts] = createSignal(loadAccounts());
    onCleanup(subscribeAccountChanges(setAccounts));
    const accountName = createMemo(() => {
        const id = state()?.judge_account;
        const account = id ? accounts().find((a) => a.id === id) : undefined;
        return account ? accountLabel(account, accounts()) : undefined;
    });
    // Off stays quiet; a mode shows in the accent; a pause or a stuck turn asks for attention.
    const asks = () => detail() === "paused" || detail() === "stuck";
    const tone = (): UiTone => (error() ? "danger" : !on() ? "quiet" : asks() ? "attention" : mode() === "off" ? "quiet" : "accent");
    // The master switch is the person's, in Settings: while it is off every chip says so, whatever the agent's own mode.
    const on = () => supervisorEnabled(settingsAtom());
    const open = (e: MouseEvent) => {
        e.stopPropagation();
        e.preventDefault();
        openMenuAt(
            supervisorMenuItems(
                mode(),
                (next) => {
                    setError(null);
                    void props.onSet(next).then(setError);
                },
                on(),
                props.onInitiatives
            ),
            e,
            { header: supervisorMenuHeader(on()) }
        );
    };
    return (
        <Show when={supervisorSupported(props.meta)}>
            <Button
                tone={tone()}
                density="compact"
                // Switched off: a different shape (the person with a slash), not only a duller tone.
                icon={on() ? "user-shield" : "user-slash"}
                class={clsx(
                    "swarm-supervisor-chip",
                    `swarm-supervisor-chip--${mode()}`,
                    !on() && "swarm-supervisor-chip--switched-off",
                    detail() === "paused" && "swarm-supervisor-chip--paused",
                    detail() === "stuck" && "swarm-supervisor-chip--stuck",
                    detail() === "not judged" && "swarm-supervisor-chip--not-judged",
                    (aims()?.slipped || aims()?.stopped) && on() && "swarm-supervisor-chip--slipped",
                    !!error() && "swarm-supervisor-chip--error"
                )}
                title={error() ?? supervisorChipTitle(mode(), state(), on(), accountName()) + aimsTitle()}
                aria-label={on() ? t("swarm.supervisor.modeLine", { mode: MODE_LABELS[mode()] }) : t("swarm.supervisor.chipOffLabel", { mode: MODE_LABELS[mode()] })}
                onClick={open}
                onContextMenu={open}
            />
        </Show>
    );
}

/** How many initiatives the agent keeps to; that one has slipped and the reminder is unanswered; or that reminders of one stopped. */
function initiativeWords(a: NonNullable<ReturnType<typeof readInitiativeSummary>>): string {
    if (a.slipped) return t("swarm.initiatives.chipSlipped");
    if (a.stopped) return t("swarm.initiatives.chipStopped");
    if (a.active === 0) return t("swarm.initiatives.chipPaused");
    if (a.paused) return t("swarm.initiatives.chipNoLooks");
    return t(a.active === 1 ? "swarm.initiatives.chipOne" : "swarm.initiatives.chipMany", { n: a.active });
}

/**
 * The Supervisor's words as a tag on the row's line: the mode, what it is doing and the initiatives. The button beside
 * the checkbox is the icon alone, so every row's icon and name start at the same place. Nothing for Off with no
 * initiatives, or while the Supervisor is switched off.
 */
export function SupervisorWords(props: { meta: Meta; live: boolean }): JSX.Element {
    const shown = createMemo(() => {
        if (!supervisorSupported(props.meta) || !supervisorEnabled(settingsAtom())) return null;
        const mode = supervisorModeInForce(props.meta);
        const detail = supervisorChipDetail(readSupervisorState(props.meta), mode, props.live);
        const aims = readInitiativeSummary(props.meta);
        const parts: { class: string; text: string }[] = [];
        if (mode !== "off") parts.push({ class: "swarm-supervisor-mode", text: MODE_LABELS[mode] });
        if (detail) parts.push({ class: "swarm-supervisor-detail", text: detail });
        if (aims) parts.push({ class: "swarm-supervisor-aims", text: initiativeWords(aims) });
        if (parts.length === 0) return null;
        // A pause, a stuck turn or a slipped initiative asks for the person.
        const asks = detail === "paused" || detail === "stuck" || !!aims?.slipped || !!aims?.stopped;
        return { parts, tone: asks ? ("warn" as const) : ("neutral" as const) };
    });
    return (
        <Show when={shown()}>
            {(s) => (
                <Tag tone={s().tone} class="swarm-supervisor-words">
                    <For each={s().parts}>
                        {(part, i) => (
                            <>
                                {i() > 0 ? " · " : ""}
                                <span class={part.class}>{part.text}</span>
                            </>
                        )}
                    </For>
                </Tag>
            )}
        </Show>
    );
}

/** The decisions shown in the row's Supervisor bucket, newest first. Only
 *  while a mode is set: an Off pane's history stays in meta, out of the way. */
export function supervisorRows(meta: Meta): SupervisorDecision[] {
    if (supervisorModeInForce(meta) === "off") return [];
    return [...(readSupervisorState(meta)?.history ?? [])].reverse();
}

const actionLabel = (action: SupervisorDecision["action"]): string => {
    switch (action) {
        case "continued":
            return t("swarm.supervisor.action.continued");
        case "paused":
            return t("swarm.supervisor.action.paused");
        case "done":
            return t("swarm.supervisor.action.done");
        case "waited":
            return t("swarm.supervisor.action.waited");
        case "no_verdict":
            return t("swarm.supervisor.action.noVerdict");
        case "mode_set":
            return t("swarm.supervisor.action.modeSet");
        case "stopped":
            return t("swarm.supervisor.action.stopped");
        case "stuck":
            return t("swarm.supervisor.action.stuck");
        case "cancelled":
            return t("swarm.supervisor.action.cancelled");
    }
};

function timeOf(ms: number): string {
    return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

export function SupervisorBucket(props: { rows: SupervisorDecision[] }): JSX.Element {
    return (
        <Show when={props.rows.length > 0}>
            <div class="swarm-bucket swarm-bucket--supervisor">
                <div class="swarm-bucket-header">
                    <span class="swarm-bucket-label">{t("swarm.supervisor.bucket")}</span>
                    <span class="swarm-bucket-count">{props.rows.length}</span>
                </div>
                <For each={props.rows}>
                    {(row) => (
                        <div
                            classList={{
                                "swarm-supervisor-row": true,
                                [`swarm-supervisor-row--${row.action}`]: true,
                            }}
                        >
                            <span class="swarm-supervisor-time">{timeOf(row.at_ms)}</span>
                            <span class="swarm-supervisor-action">{actionLabel(row.action)}</span>
                            <span class="swarm-supervisor-reason" {...tip(row.reason ?? "")}>
                                {row.reason ?? ""}
                            </span>
                        </div>
                    )}
                </For>
            </div>
        </Show>
    );
}

/** Sets one agent's Supervisor mode, from its row; a refusal (not a Claude
 *  agent) comes back for the chip to show. */
export async function setSupervisorMode(blockId: string, mode: SupervisorMode): Promise<string | null> {
    try {
        const result = await RpcApi.SupervisorSetModeCommand(TabRpcClient, { targets: [blockId], mode });
        return result.failed[0]?.error ?? null;
    } catch (e) {
        return e instanceof Error ? e.message : String(e);
    }
}
