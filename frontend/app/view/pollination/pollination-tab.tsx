// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Mind pane's Pollination section (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §7):
// the offers between agents, newest first: who offered what to whom, what became of it, and an undo that puts both sides back;
// and the entries a lessons pass proposed for Global Memory, which a person applies or rejects in Dreams.
// It only reads the record; an undo runs through the same decision Dreams makes.
// reactive-coverage: one-shot the offers change when a pass runs, so the tab reads them when it opens and on Refresh

import { createMemo, createSignal, For, onMount, Show, type JSX } from "solid-js";
import { Button, EmptyState, Notice, PaneBody, PaneScroll, Pill } from "@/app/element/ui";
import { formatLocale, t } from "@/app/i18n/i18n";
import { getSettingsKeyAtom } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { openMemory } from "@/app/store/section-panes";
import { TabRpcClient } from "@/app/store/rpc-util";
import { errorText, find } from "../dreams/dreams-model";
import {
    canUndo,
    hasPointer,
    INTENTS,
    isWaiting,
    parseOffers,
    parseProposals,
    PROPOSAL_STATES,
    receiptFile,
    STATES,
    summary,
    type OfferRow,
    type ProposalRow,
} from "./pollination-model";
import "./pollination-tab.scss";

const when = (ms: number): string => (ms > 0 ? new Date(ms).toLocaleString(formatLocale()) : "");

/** The undo of one offer: the receiver's keep or merge goes, and so does the pointer its source wrote for it. */
function UndoOffer(props: { offer: OfferRow; onDone: () => void }): JSX.Element {
    const [busy, setBusy] = createSignal(false);
    const [stale, setStale] = createSignal<string[]>([]);
    const [failed, setFailed] = createSignal<string | null>(null);
    const undo = () => {
        setBusy(true);
        setStale([]);
        setFailed(null);
        RpcApi.DreamRevertCommand(TabRpcClient, { id: props.offer.receiver_dream_id, op_id: props.offer.receiver_op_id })
            .then(
                (r) => (r.stale.length > 0 ? setStale(r.stale) : props.onDone()),
                (e) => setFailed(t("memory.pollination.undoFailed", { error: errorText(e) }))
            )
            .finally(() => setBusy(false));
    };
    return (
        <div class="pollination-undo">
            <Button
                density="compact"
                busy={busy()}
                title={t("memory.pollination.undoTip", { receiver: props.offer.receiver_name, source: props.offer.source_name })}
                onClick={undo}
            >
                {t("memory.pollination.undo")}
            </Button>
            <Show when={stale().length > 0}>
                <Notice tone="warning">{t("memory.pollination.undoStale", { files: stale().join(", ") })}</Notice>
            </Show>
            <Show when={failed()}>
                <Notice tone="danger">{failed()}</Notice>
            </Show>
        </div>
    );
}

/** What an offer says when it is opened: why it was made, what was offered, and what became of it. */
function OfferDetail(props: { offer: OfferRow; onChanged: () => void }): JSX.Element {
    const o = () => props.offer;
    return (
        <div class="pollination-detail">
            <Show when={o().reason}>
                <p class="pollination-line">{t("memory.pollination.why", { source: o().source_name, reason: o().reason })}</p>
            </Show>
            <Show when={o().outcome_reason}>
                <p class="pollination-line">{t("memory.pollination.outcome", { reason: o().outcome_reason })}</p>
            </Show>
            <Show when={receiptFile(o().receipt)}>
                <p class="pollination-line">{t("memory.pollination.receipt", { receiver: o().receiver_name, file: receiptFile(o().receipt) })}</p>
            </Show>
            <Show when={hasPointer(o())}>
                <p class="pollination-line">{t("memory.pollination.pointer", { source: o().source_name })}</p>
            </Show>
            <p class="pollination-label">{t("memory.pollination.offered")}</p>
            <pre class="pollination-text">{o().text}</pre>
            <Show when={canUndo(o())}>
                <UndoOffer offer={o()} onDone={props.onChanged} />
            </Show>
        </div>
    );
}

function OfferLine(props: { offer: OfferRow; onChanged: () => void }): JSX.Element {
    const [open, setOpen] = createSignal(false);
    const o = () => props.offer;
    const state = () => find(STATES, o().state);
    const intent = () => find(INTENTS, o().intent);
    return (
        <li class="pollination-row">
            <Button variant="row" class="pollination-head" aria-expanded={open()} onClick={() => setOpen(!open())}>
                <span class="pollination-who">{t("memory.pollination.row", { source: o().source_name, receiver: o().receiver_name })}</span>
                <span class="pollination-note">{o().source_note}</span>
                <Pill tone={state()?.tone ?? "neutral"}>{state() ? t(state()!.labelKey) : o().state}</Pill>
                <span class="pollination-intent">{intent() ? t(intent()!.labelKey) : o().intent}</span>
                <span class="pollination-when">{when(o().decided_at_ms || o().created_at_ms)}</span>
            </Button>
            <Show when={open()}>
                <OfferDetail offer={o()} onChanged={props.onChanged} />
            </Show>
        </li>
    );
}

/** One entry proposed for Global Memory: opened, it says why, shows the text and, while it waits, where to decide. */
function ProposalLine(props: { proposal: ProposalRow }): JSX.Element {
    const [open, setOpen] = createSignal(false);
    const p = () => props.proposal;
    const state = () => find(PROPOSAL_STATES, p().state);
    return (
        <li class="pollination-row">
            <Button variant="row" class="pollination-head" aria-expanded={open()} onClick={() => setOpen(!open())}>
                <span class="pollination-who">{p().title || t("memory.pollination.proposal.untitled")}</span>
                <Pill tone={state()?.tone ?? "neutral"}>{state() ? t(state()!.labelKey) : p().state}</Pill>
                <span class="pollination-when">{when(p().created_at_ms)}</span>
            </Button>
            <Show when={open()}>
                <div class="pollination-detail">
                    <Show when={p().reason}>
                        <p class="pollination-line">{t("memory.pollination.proposal.why", { reason: p().reason })}</p>
                    </Show>
                    <p class="pollination-label">{t("memory.pollination.proposal.text")}</p>
                    <pre class="pollination-text">{p().text}</pre>
                    <Show when={isWaiting(p())}>
                        <div class="pollination-undo">
                            <Button density="compact" title={t("memory.pollination.proposal.reviewTip")} onClick={() => void openMemory("dreams")}>
                                {t("memory.pollination.proposal.review")}
                            </Button>
                        </div>
                    </Show>
                </div>
            </Show>
        </li>
    );
}

export function PollinationTab(): JSX.Element {
    const enabled = () => getSettingsKeyAtom("pollination:enabled")() === true;
    const [offers, setOffers] = createSignal<OfferRow[] | null>(null);
    const [proposals, setProposals] = createSignal<ProposalRow[]>([]);
    const [loading, setLoading] = createSignal(true);
    const [error, setError] = createSignal<string | null>(null);
    // Only the newest request's answer is kept: a refresh pressed twice quickly must not end on the first one's.
    let latest = 0;
    const load = (): void => {
        const mine = ++latest;
        setLoading(true);
        setError(null);
        RpcApi.PollinationCommand(TabRpcClient, {})
            .then(
                (r) => {
                    if (mine !== latest) return;
                    setOffers(parseOffers(r.answer));
                    setProposals(parseProposals(r.answer));
                },
                (e) => {
                    if (mine === latest) setError(errorText(e));
                }
            )
            .finally(() => {
                if (mine === latest) setLoading(false);
            });
    };
    onMount(load);
    const counts = createMemo(() => summary(offers() ?? []));
    const waiting = createMemo(() => proposals().filter(isWaiting).length);
    return (
        <PaneBody class="pollination-tab">
            <div class="pollination-toolbar">
                <p class="pollination-off">{enabled() ? t("memory.pollination.on") : t("memory.pollination.off")}</p>
                <Button density="compact" busy={loading()} title={t("memory.pollination.refreshTip")} onClick={load}>
                    {t("memory.pollination.refresh")}
                </Button>
            </div>
            <PaneScroll>
                <Show when={error()}>
                    <Notice tone="danger">{t("memory.pollination.loadError", { error: error() })}</Notice>
                </Show>
                <Show when={!loading() && !error() && offers()?.length === 0 && proposals().length === 0}>
                    <EmptyState icon="seedling">{t("memory.pollination.empty")}</EmptyState>
                </Show>
                <Show when={proposals().length > 0}>
                    <p class="pollination-counts">{t("memory.pollination.proposals.counts", { waiting: waiting(), total: proposals().length })}</p>
                    <p class="pollination-label">{t("memory.pollination.proposals.note")}</p>
                    <ul class="pollination-list">
                        <For each={proposals()}>{(p) => <ProposalLine proposal={p} />}</For>
                    </ul>
                </Show>
                <Show when={offers()?.length}>
                    <p class="pollination-counts">{t("memory.pollination.counts", counts())}</p>
                    <ul class="pollination-list">
                        <For each={offers()}>{(o) => <OfferLine offer={o} onChanged={load} />}</For>
                    </ul>
                </Show>
            </PaneScroll>
        </PaneBody>
    );
}

PollinationTab.displayName = "PollinationTab";
