// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What needs the person, across the top of the foreman's pane (docs/specs/SPEC_FOREMAN_PANE_2026_12_24.md §2). The list
 * is the status bar's own (`use-summary.ts`), so it is drawn from the real requests and there is no second one. Nothing
 * is answered here: a row's button goes to where its request is answered. The pane's own requests are left out, since
 * they are in the pane already.
 */

import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show, type Accessor, type JSX } from "solid-js";

import { readSeatMeta } from "@/app/agent-model/seat-format";
import { Button } from "@/app/element/ui";
import { useTick } from "@/app/hook/useTick";
import { t } from "@/app/i18n/i18n";
import { isParkedItem } from "@/app/notification/attention-go";
import { attentionTint } from "@/app/notification/attention-list";
import { goToSummaryRow } from "@/app/statusbar/summary-go";
import type { Summary, SummaryClick, SummaryRow } from "@/app/statusbar/summary";
import { rowButton, rowButtonLabel, SUMMARY_TEXT } from "@/app/statusbar/summary-text";
import { useSummary, type SummaryStatusProps } from "@/app/statusbar/use-summary";
import { waitedFor } from "@/app/statusbar/waited-for";
import { getApi } from "@/app/store/global";

import { ForemanOfferFor } from "./ForemanOffer";
import "./ForemanStrip.scss";

/** How many rows show before "+N more". */
const SHOWN = 3;
/** Under this height, in the strip's own pixels, the pane is short and the strip folds to one line. */
export const SHORT_PANE_PX = 480;

/**
 * The rows the strip lists: every waiting row of the summary but the Kanban's (it has a line of its own), without what
 * is asked in pane `blockId`. Oldest first; a row whose age is not known comes after those with one.
 */
export function stripRows(summary: Summary, blockId: string): SummaryRow[] {
    const age = (row: SummaryRow) => (row.since > 0 ? row.since : Number.MAX_SAFE_INTEGER);
    return summary.parts
        .filter((part) => part.id !== "agents" && part.id !== "tasks")
        .flatMap((part) => part.rows)
        .filter((row) => !(row.click.to === "pane" && row.click.item.blockId === blockId))
        .sort((a, b) => age(a) - age(b));
}

/** A browser tab holds no host key. The Vault opens only in the app, so a tab says where to answer instead of going. */
const inBrowserTab = (): boolean => !getApi()?.getAuthKey?.();

/** Whether the pane holding `root` is short, kept up to date as it is resized or zoomed. */
function useShortPane(root: () => HTMLElement | undefined): Accessor<boolean> {
    const [short, setShort] = createSignal(false);
    onMount(() => {
        const el = root();
        const pane = el?.parentElement;
        if (!el || !pane || typeof ResizeObserver === "undefined") return;
        const measure = () => {
            const zoom = Number.parseFloat(getComputedStyle(el).zoom) || 1;
            // 0 is no measurement (the pane is not shown): it stays as it was.
            if (pane.clientHeight > 0) setShort(pane.clientHeight / zoom < SHORT_PANE_PX);
        };
        const observer = new ResizeObserver(measure);
        observer.observe(pane);
        measure();
        onCleanup(() => observer.disconnect());
    });
    return short;
}

interface StripRowProps {
    row: SummaryRow;
    now: number;
    browserTab: boolean;
    go: (click: SummaryClick) => void;
}

function StripRow(props: StripRowProps): JSX.Element {
    const row = () => props.row;
    const parked = () => {
        const click = row().click;
        return click.to === "pane" && isParkedItem(click.item);
    };
    const anotherWindow = () => {
        const click = row().click;
        return click.to === "pane" && !click.item.local;
    };
    const appOnly = () => props.browserTab && row().part === "vault";
    return (
        <li class="agent-foreman-strip-row" data-part={row().part}>
            <span class="agent-foreman-strip-name" style={{ color: attentionTint(row().color) }}>
                {row().name}
            </span>
            <span class="agent-foreman-strip-what">
                {row().what}
                {anotherWindow() ? SUMMARY_TEXT.anotherWindow : ""}
            </span>
            <span class="agent-foreman-strip-age">{row().since > 0 ? waitedFor(row().since, props.now) : ""}</span>
            <Show when={!appOnly()} fallback={<span class="agent-foreman-strip-elsewhere">{t("foremanStrip.inTheApp")}</span>}>
                <Button density="compact" class="agent-foreman-strip-go" aria-label={rowButtonLabel(row().click, row().name, parked())} onClick={() => props.go(row().click)}>
                    {rowButton(row().click, parked())}
                </Button>
            </Show>
        </li>
    );
}

export interface ForemanStripProps {
    /** The pane the strip is in: what is asked there is not listed. */
    blockId: string;
    /** What the list is made from; default is what the status bar reads. */
    data?: SummaryStatusProps;
    /** What a row's button runs; default is the status bar's. */
    go?: (click: SummaryClick) => void;
    /** Whether this is AgentMux in a browser tab; default is read from the host. */
    browserTab?: boolean;
}

export function ForemanStrip(props: ForemanStripProps): JSX.Element {
    let root: HTMLElement | undefined;
    const summary = useSummary(props.data ?? {});
    const tick = useTick(10_000);
    const now = createMemo(() => (tick(), Date.now()));
    const rows = createMemo(() => stripRows(summary(), props.blockId));
    const byKey = createMemo(() => new Map(rows().map((row) => [row.key, row])));
    const tasks = createMemo(() => summary().parts.find((part) => part.id === "tasks")?.count ?? 0);
    const total = () => rows().length + tasks();
    const [all, setAll] = createSignal(false);
    const [unfolded, setUnfolded] = createSignal(false);
    const short = useShortPane(() => root);
    const folded = () => short() && !unfolded();
    // Keys, not rows: the list is made again as ages move on, and a row kept by its key keeps the keyboard on its button.
    const shown = createMemo(() => (all() ? rows() : rows().slice(0, SHOWN)).map((row) => row.key));
    const hidden = () => Math.max(0, rows().length - SHOWN);
    // With no rows left over there is nothing to fold back, so the next overflow starts folded.
    createEffect(() => {
        if (hidden() === 0) setAll(false);
    });
    const go = (click: SummaryClick) => (props.go ?? ((c: SummaryClick) => void goToSummaryRow(c)))(click);
    const browserTab = () => props.browserTab ?? inBrowserTab();

    return (
        <section ref={(el) => (root = el)} class="agent-foreman-strip" aria-label={t("foremanStrip.label")}>
            <Show when={total() > 0} fallback={<p class="agent-foreman-strip-none">{t("foremanStrip.nothing")}</p>}>
                <div class="agent-foreman-strip-head">
                    <h3 class="agent-foreman-strip-title">
                        {folded() ? t("foremanStrip.folded", { count: total() }) : t("foremanStrip.title", { count: total() })}
                    </h3>
                    <Show when={short()}>
                        <Button density="compact" aria-expanded={unfolded()} onClick={() => setUnfolded(!unfolded())}>
                            {unfolded() ? t("foremanStrip.hide") : t("foremanStrip.show")}
                        </Button>
                    </Show>
                </div>
                <Show when={!folded()}>
                    <div class="agent-foreman-strip-body">
                        <ul class="agent-foreman-strip-rows">
                            <For each={shown()}>
                                {(key) => (
                                    <Show when={byKey().get(key)}>
                                        {(row) => <StripRow row={row()} now={now()} browserTab={browserTab()} go={go} />}
                                    </Show>
                                )}
                            </For>
                        </ul>
                        <Show when={hidden() > 0}>
                            <Button density="compact" variant="chrome" class="agent-foreman-strip-more" aria-expanded={all()} onClick={() => setAll(!all())}>
                                {all() ? t("foremanStrip.less") : t("foremanStrip.more", { count: hidden() })}
                            </Button>
                        </Show>
                        <Show when={tasks() > 0}>
                            <div class="agent-foreman-strip-board">
                                <span>{t("foremanStrip.board", { count: tasks() })}</span>
                                <Button density="compact" onClick={() => go({ to: "kanban" })}>
                                    {t("foremanStrip.openBoard")}
                                </Button>
                            </div>
                        </Show>
                    </div>
                </Show>
            </Show>
        </section>
    );
}

/**
 * What a pane shows about the foreman: the strip in the foreman's pane, and the one-time offer in the pane of the agent
 * that could be it. The seat is on the pane's meta, so both come and go with it. Neither is in a pane over another
 * computer's agent (`remote`): the list is of what waits on this computer.
 */
export function ForemanPanelsFor(props: { blockId: string; block: Accessor<Block | undefined | null>; remote?: boolean }): JSX.Element {
    return (
        <>
            <Show when={!props.remote && readSeatMeta(props.block()?.meta)?.role === "foreman"}>
                <ForemanStrip blockId={props.blockId} />
            </Show>
            <ForemanOfferFor meta={props.block()?.meta} remote={props.remote} />
        </>
    );
}
