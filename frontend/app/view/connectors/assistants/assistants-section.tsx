// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Connectors, Assistants (docs/specs/SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP_2026_12_15.md, 2A step 1 and 6): the assistants
// the person has connected, one row each with its status and what it may do, and Pause, Resume and End connection on the
// row. A confirm to end a connection is a panel under the row, not a modal. Switching a scope on is the person's consent,
// so it is made here, by the person's click; an agent that wants more can only ask, and the ask waits on the row.

import { createEffect, createSignal, For, on, Show, type JSX } from "solid-js";

import { tip } from "@/app/element/tip";
import { Button, ConfirmPanel, EmptyState, Field, Notice, Pill, SectionHeader, Select, StatusDot, Switch } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { accountSignInOffered } from "@/app/store/server-caps";
import "@/app/view/identity/identity-view.scss";
import type { AssistantEnded } from "@/types/rpc/AssistantEnded";
import type { AssistantRow } from "@/types/rpc/AssistantRow";
import { AssistantActivity, AssistantTally } from "./assistants-activity";
import { Address, ConnectCard } from "./assistants-connect";
import {
    ageOf,
    answersLine,
    scopesOfferedTo,
    briefStatus,
    clockOf,
    createAssistantsModel,
    permissionsLine,
    scopeLabel,
    scopesWith,
    waitingForAssistant,
    type AssistantsModel,
} from "./assistants-model";
import { tokenExpiresOn } from "./assistants-token";
import { tokenUnshown, unshownTokenIds } from "./assistants-unshown";
import { vendorName } from "./assistants-vendors";
import "./assistants.scss";

/** The scopes a connection holds that this build can switch, never fewer than one stays on. */
function lastOne(row: AssistantRow, id: string): boolean {
    return row.scopes.length <= 1 && row.scopes.includes(id);
}

function ScopeSwitches(props: { row: AssistantRow; m: AssistantsModel }): JSX.Element {
    return (
        <div class="assistants-scopes" role="group" aria-label={t("connectors.assistants.scopes")}>
            <For each={scopesOfferedTo(props.row.vendor)}>
                {(s) => (
                    <Field label={s.label()} description={s.tip()} layout="compact">
                        <Switch
                            checked={props.row.scopes.includes(s.id)}
                            disabled={props.m.held(props.row.id) || lastOne(props.row, s.id)}
                            onChange={(on) => void props.m.setScopes(props.row.id, scopesWith(props.row.scopes, s.id, on))}
                        />
                    </Field>
                )}
            </For>
            <Show when={props.row.scopes.length <= 1}>
                <p class="assistants-note">{t("connectors.assistants.lastScope")}</p>
            </Show>
        </div>
    );
}

/** A public-only assistant (Grok, Meta Muse) sees nothing until the person says its board holds public work only. */
function PublicMark(props: { row: AssistantRow; m: AssistantsModel }): JSX.Element {
    return (
        <div class="assistants-public">
            <Field label={t("connectors.assistants.public.label")} description={t("connectors.assistants.public.tip", { name: props.row.name })} layout="compact">
                <Switch
                    checked={props.row.public}
                    disabled={props.m.held(props.row.id)}
                    onChange={(on) => void props.m.setPublic(props.row.id, on)}
                />
            </Field>
            <Show when={!props.row.public}>
                <p class="assistants-note">{t("connectors.assistants.public.closed", { name: props.row.name })}</p>
            </Show>
        </div>
    );
}

function Wanted(props: { row: AssistantRow; m: AssistantsModel }): JSX.Element {
    const allow = () => {
        const all = props.row.wanted.reduce((now, id) => scopesWith(now, id, true), props.row.scopes);
        return props.m.setScopes(props.row.id, all);
    };
    return (
        <Notice
            title={t("connectors.assistants.wanted.title", { name: props.row.name })}
            actions={
                <>
                    <Button tone="accent" density="compact" disabled={props.m.held(props.row.id)} onClick={() => allow()}>
                        {t("connectors.assistants.wanted.allow")}
                    </Button>
                    <Button density="compact" disabled={props.m.held(props.row.id)} onClick={() => props.m.dismiss(props.row.id)}>
                        {t("connectors.assistants.wanted.dismiss")}
                    </Button>
                </>
            }
        >
            {t("connectors.assistants.wanted.body", { what: props.row.wanted.map(scopeLabel).join(", ") })}
        </Notice>
    );
}

/** What the status light and the pill say. Waiting is a connected row the assistant has never called. */
function rowStatus(row: AssistantRow): { dot: "ok" | "busy" | "warn"; pill: "ok" | "warn" | "accent"; label: string } {
    if (row.status === "paused") return { dot: "warn", pill: "warn", label: t("connectors.assistants.status.paused") };
    if (waitingForAssistant(row)) return { dot: "busy", pill: "accent", label: t("connectors.assistants.waiting") };
    return { dot: "ok", pill: "ok", label: t("connectors.assistants.status.active") };
}

/** Last used, or never used. A row that is waiting says so in its pill, so this line stays empty. */
function usedLabel(row: AssistantRow): string {
    if (waitingForAssistant(row)) return "";
    if (row.last_used_at == null) return t("connectors.assistants.neverUsed");
    return t("connectors.assistants.lastUsed", { age: ageOf(row.last_used_at, Date.now()) });
}

/** AgentMux Cloud paused the connection itself. It resumes on its own; the person's Pause and Resume stay. */
function CloudPause(props: { row: AssistantRow }): JSX.Element {
    const text = () => {
        const until = props.row.paused_until;
        return until == null
            ? t("connectors.assistants.pausedAbuse.none")
            : t("connectors.assistants.pausedAbuse", { when: clockOf(until) });
    };
    return (
        <p class="assistants-note" data-pause="abuse">
            {text()}
        </p>
    );
}

/** Has this computer answer for the assistant, where another one does now. */
function AnswerHere(props: { row: AssistantRow; m: AssistantsModel; busy: boolean }): JSX.Element {
    return (
        <Show when={props.row.answers !== "here" && props.row.answers !== ""}>
            <Button density="compact" disabled={props.busy} onClick={() => props.m.answerHere(props.row.id)}>
                {t("connectors.assistants.answerHere")}
            </Button>
        </Show>
    );
}

/** Who receives the assistant's messages: a line, or a choice when there is more than one to name. */
function Leader(props: { row: AssistantRow; m: AssistantsModel }): JSX.Element {
    // The recorded leader may have lost the leader seat since. It still receives the messages, so it is listed, marked.
    const choices = () => {
        const { leader, leaders } = props.row;
        const listed = leaders.map((l) => ({ value: l, label: l }));
        if (leader && !leaders.includes(leader)) {
            listed.unshift({ value: leader, label: t("connectors.assistants.leader.noSeat", { name: leader }) });
        }
        return listed;
    };
    return (
        <Show when={choices().length > 1} fallback={
            <Show when={props.row.leader}>
                <p class="assistants-note">{t("connectors.assistants.leader", { name: props.row.leader ?? "" })}</p>
            </Show>
        }>
            <Field label={t("connectors.assistants.leader.choose")} description={t("connectors.assistants.leader.tip")} layout="compact">
                <Select
                    value={props.row.leader ?? ""}
                    options={choices()}
                    disabled={props.m.held(props.row.id)}
                    onChange={(leader) => void props.m.setLeader(props.row.id, leader)}
                />
            </Field>
        </Show>
    );
}

function Row(props: { row: AssistantRow; m: AssistantsModel; visible: () => boolean }): JSX.Element {
    const [scopesOpen, setScopesOpen] = createSignal(false);
    const [activityOpen, setActivityOpen] = createSignal(false);
    const [ending, setEnding] = createSignal(false);
    // Pause, Resume and Disconnect stay open while the list cannot be read: the person can always stop an assistant.
    const busy = () => props.m.busy() === props.row.id;
    const paused = () => props.row.status === "paused";
    const status = () => rowStatus(props.row);
    const used = () => usedLabel(props.row);
    return (
        <li class="assistants-row" data-assistant={props.row.id} data-status={props.row.status}>
            <div class="assistants-head">
                <StatusDot tone={status().dot} label={status().label} />
                <span class="assistants-name">{props.row.name}</span>
                <span class="assistants-vendor" data-vendor={props.row.vendor}>{vendorName(props.row.vendor)}</span>
                <Pill tone={status().pill}>{status().label}</Pill>
                <Show when={used()}>
                    <span class="assistants-meta">{used()}</span>
                </Show>
            </div>
            <Show when={props.row.expires_at}>
                {(at) => <p class="assistants-note">{t("connectors.assistants.endsOn", { when: tokenExpiresOn(at()) })}</p>}
            </Show>
            <div class="assistants-board">{t("connectors.assistants.board", { name: props.row.name })}</div>
            <p class="assistants-permissions">{permissionsLine(props.row.scopes)}</p>
            <Show when={props.row.answers !== ""}>
                <p class="assistants-note" data-answers={props.row.answers}>{answersLine(props.row)}</p>
            </Show>
            <Leader row={props.row} m={props.m} />
            <AssistantTally id={props.row.id} visible={props.visible} epoch={props.m.refreshEpoch} />
            <Show when={props.row.status === "paused" && props.row.paused_for === "abuse"}>
                <CloudPause row={props.row} />
            </Show>
            <Show when={tokenUnshown(props.row.id)}>
                <Notice tone="warning">{t("connectors.assistants.token.notShown")}</Notice>
            </Show>
            <Show when={props.row.public_only}>
                <PublicMark row={props.row} m={props.m} />
            </Show>
            <Show when={props.row.wanted.length > 0}>
                <Wanted row={props.row} m={props.m} />
            </Show>
            <div class="assistants-actions">
                <Button density="compact" pressed={activityOpen()} aria-expanded={activityOpen()} onClick={() => setActivityOpen(!activityOpen())}>
                    {t("connectors.assistants.activity")}
                </Button>
                <Button density="compact" pressed={scopesOpen()} aria-expanded={scopesOpen()} onClick={() => setScopesOpen(!scopesOpen())}>
                    {t("connectors.assistants.scopes")}
                </Button>
                <Show
                    when={paused()}
                    fallback={
                        <Button density="compact" disabled={busy()} onClick={() => props.m.pause(props.row.id)} {...tip(t("connectors.assistants.pauseTip"))}>
                            {t("connectors.assistants.pause")}
                        </Button>
                    }
                >
                    <Button density="compact" tone="accent" disabled={busy()} onClick={() => props.m.resume(props.row.id)}>
                        {t("connectors.assistants.resume")}
                    </Button>
                </Show>
                <AnswerHere row={props.row} m={props.m} busy={busy()} />
                <Button density="compact" tone="danger" disabled={busy() || ending()} onClick={() => setEnding(true)}>
                    {t("connectors.assistants.revoke")}
                </Button>
            </div>
            <Show when={activityOpen()}>
                <AssistantActivity id={props.row.id} board={props.row.board} visible={props.visible} epoch={props.m.refreshEpoch} />
            </Show>
            <Show when={scopesOpen()}>
                <ScopeSwitches row={props.row} m={props.m} />
            </Show>
            <Show when={ending()}>
                <ConfirmPanel
                    destructive
                    title={t("connectors.assistants.revokeConfirm.title", { name: props.row.name })}
                    confirmLabel={t("connectors.assistants.revokeConfirm.confirm")}
                    cancelLabel={t("connectors.assistants.revokeConfirm.cancel")}
                    onConfirm={async () => {
                        // A connection that could not be ended keeps its panel; the reason is in the error above the list.
                        if (await props.m.revoke(props.row.id)) setEnding(false);
                    }}
                    onCancel={() => setEnding(false)}
                >
                    {t("connectors.assistants.revokeConfirm.body")}
                </ConfirmPanel>
            </Show>
        </li>
    );
}

/** A workspace that gets its account from AgentMux Cloud has no sign-in to read or change the person's assistants with. */
function DesktopOnly(): JSX.Element {
    return (
        <div class="identity-view accounts-manager">
            <div class="identity-body accounts-manager-body">
                <section class="ui-card-section ui-density-compact connectors-section assistants" aria-label={t("connectors.assistants.title")}>
                    <SectionHeader title={t("connectors.assistants.title")} />
                    <EmptyState title={t("connectors.assistants.desktopOnly.title")}>{t("connectors.assistants.desktopOnly.body")}</EmptyState>
                </section>
            </div>
        </div>
    );
}

/** A connection that ran out: what it was and the day, so the person knows why it stopped. */
function EndedRow(props: { row: AssistantEnded }): JSX.Element {
    return (
        <li class="assistants-row" data-assistant={props.row.id} data-status="ended">
            <div class="assistants-head">
                <StatusDot tone="warn" label={t("connectors.assistants.status.ended")} />
                <span class="assistants-name">{props.row.name}</span>
                <span class="assistants-vendor" data-vendor={props.row.vendor}>{vendorName(props.row.vendor)}</span>
                <Pill tone="warn">{t("connectors.assistants.status.ended")}</Pill>
            </div>
            <p class="assistants-note">{t("connectors.assistants.endedOn", { when: tokenExpiresOn(props.row.ended_at) })}</p>
        </li>
    );
}

export function AssistantsSection(props: { visible: () => boolean }): JSX.Element {
    return (
        <Show when={accountSignInOffered()} fallback={<DesktopOnly />}>
            <AssistantsList visible={props.visible} />
        </Show>
    );
}

function AssistantsList(props: { visible: () => boolean }): JSX.Element {
    // The ids the list had when the connect card opened: one that is not among them is the assistant that just signed in.
    // A connection this card just minted is added here, and the card stays up while its token is on screen.
    const [connecting, setConnecting] = createSignal<string[] | null>(null);
    const [tokenShown, setTokenShown] = createSignal(false);
    const m = createAssistantsModel(props.visible, () => connecting() !== null);
    const rows = () => m.list()?.assistants ?? [];
    // A mint that finishes after the card is gone leaves a live connection. Read the list again so its row can say so.
    createEffect(
        on(unshownTokenIds, (ids, prev) => {
            if (prev == null || ids.size === prev.size) return;
            void m.refresh();
        })
    );
    const closeCard = () => {
        setTokenShown(false);
        setConnecting(null);
    };
    const noteMint = (id: string) => {
        setTokenShown(true);
        const before = connecting();
        if (before && !before.includes(id)) setConnecting([...before, id]);
    };
    createEffect(
        on(
            () => rows().map((r) => r.id),
            (ids) => {
                if (tokenShown()) return;
                const before = connecting();
                if (before && ids.some((id) => !before.includes(id))) setConnecting(null);
            }
        )
    );
    return (
        <div class="identity-view accounts-manager">
            <div class="identity-body accounts-manager-body">
                <section class="ui-card-section ui-density-compact connectors-section assistants" aria-label={t("connectors.assistants.title")}>
                    <SectionHeader title={t("connectors.assistants.title")} count={rows().length > 0 ? rows().length : undefined}>
                        <Show when={m.list() && connecting() === null}>
                            <Button tone="accent" density="compact" icon="plus" onClick={() => setConnecting(rows().map((r) => r.id))}>
                                {t("connectors.assistants.connect.open")}
                            </Button>
                        </Show>
                        <Button density="compact" icon="rotate" onClick={() => m.refresh()}>
                            {t("connectors.assistants.refresh")}
                        </Button>
                    </SectionHeader>
                    <Show when={m.error()}>
                        <Notice tone="warning">{m.error()}</Notice>
                    </Show>
                    <Show when={m.list()} fallback={<Show when={!m.error()}><EmptyState loading /></Show>}>
                        {(list) => (
                            <>
                                <Show when={briefStatus(list().brief)}>
                                    {(line) => <p class="assistants-note">{line()}</p>}
                                </Show>
                                <Show when={connecting() !== null}>
                                    <ConnectCard url={list().mcp_url} onClose={closeCard} alive={props.visible} onMintedId={noteMint} onTokenShown={setTokenShown} />
                                </Show>
                                <Show
                                    when={rows().length > 0}
                                    fallback={<EmptyState title={t("connectors.assistants.empty.title")}>{t("connectors.assistants.empty.body")}</EmptyState>}
                                >
                                    <ul class="assistants-list">
                                        <For each={rows()}>{(row) => <Row row={row} m={m} visible={props.visible} />}</For>
                                    </ul>
                                </Show>
                                <Show when={list().ended.length > 0}>
                                    <ul class="assistants-list">
                                        <For each={list().ended}>{(row) => <EndedRow row={row} />}</For>
                                    </ul>
                                </Show>
                                <Show when={connecting() === null}>
                                    <Address url={list().mcp_url} />
                                </Show>
                            </>
                        )}
                    </Show>
                </section>
            </div>
        </div>
    );
}

AssistantsSection.displayName = "AssistantsSection";
