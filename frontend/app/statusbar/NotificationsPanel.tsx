// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The panel the notifications item opens (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §5): the kept toasts,
 * newest first, with the filters All, Unread and Errors, an X on each row, "Mark all read" and a Clear that asks inside the
 * panel. A row that was unread when the panel opened is marked "new" until it closes, and the panel marks everything read
 * when it closes. Never a modal: Esc, a click outside and the bell close it.
 */
import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { Button, CloseButton } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { formatLocale } from "@/app/i18n/i18n";
import { durableLabelKey, parseDurableAction, type DurableAction, runDurableAction, targetExists } from "@/app/notification/durable-action";
import { PlaceText } from "@/element/PlaceLink";
import { formatRelativeTime } from "@/util/format-time";
import type { NotificationRow } from "@/types/rpc/NotificationRow";
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import { pushNotification } from "@/app/store/flash-notifications";
import {
    clearHistory,
    filterRows,
    historyLoaded,
    historyRows,
    loadHistory,
    markHistoryRead,
    removeHistoryRow,
    setHistoryPanelOpen,
    type HistoryFilter,
} from "./notification-history-view";
import { checkPaneTargets, liveTargets } from "./durable-lookup";
import { NoticesSection } from "./NoticesSection";

/** A row older than this shows its date, not "N days ago" (as a toast does). */
const AGO_DAYS = 7;

const ICON: Record<string, string> = {
    error: "triangle-exclamation",
    warning: "circle-exclamation",
    update: "arrow-up-right-from-square",
    info: "circle-info",
};

/** When a row happened: relative for a week, then the date; the exact time is its tip. */
export function whenText(atMs: number, now: number): string {
    return now - atMs < AGO_DAYS * 86_400_000 ? formatRelativeTime(atMs, now, { locale: formatLocale(), nowBelowSecs: 60 }) : new Date(atMs).toLocaleString();
}

/** The sources the app has a word for; a toast from another source (a widget's, say) shows it as its sender wrote it. */
const KNOWN_SOURCES = new Set(["agents", "vault", "update", "network", "files", "app"]);

/** The area label of a row: the app's word for a known source, else the source as written. */
export function sourceLabel(source: string): string {
    return KNOWN_SOURCES.has(source) ? t(`statusbar.notifications.source.${source}`) : source;
}

function params(row: NotificationRow): Record<string, string | number> | undefined {
    if (!row.message_params) return undefined;
    try {
        return JSON.parse(row.message_params) as Record<string, string | number>;
    } catch {
        return undefined;
    }
}

function RowView(props: { row: NotificationRow; fresh: boolean; now: number; onClose: () => void }): JSX.Element {
    const [open, setOpen] = createSignal(false);
    const row = () => props.row;
    // The row's button is shown only while its target exists.
    const action = () => {
        const a = parseDurableAction(row().action);
        return a && targetExists(a, liveTargets) ? a : null;
    };
    // Acting on a row reads it, and the panel gets out of the way of what the button opens. A failure to carry
    // the action out (a module that will not load, an opener that throws) is said in a toast, not left as an
    // unhandled rejection behind the closed panel.
    const act = (a: DurableAction) => {
        markHistoryRead([row().id]);
        props.onClose();
        void Promise.resolve()
            .then(() => runDurableAction(a))
            .catch((e: unknown) => {
                pushNotification({
                    icon: "triangle-exclamation",
                    type: "error",
                    title: t("openFailed.named", { name: row().title }),
                    message: e instanceof Error ? e.message : String(e),
                    timestamp: new Date().toISOString(),
                    expiration: Date.now() + 8000,
                });
            });
    };
    return (
        <li class="notif-row" data-type={row().type} data-fresh={props.fresh ? "" : undefined} data-testid="notif-row">
            <span class="notif-row__icon" aria-hidden="true">
                <i class={`fa-solid fa-${ICON[row().type] ?? ICON.info}`} />
            </span>
            <div class="notif-row__body">
                <div class="notif-row__head">
                    <span class="notif-row__title">{row().title}</span>
                    <Show when={props.fresh}>
                        <span class="notif-row__new">{t("statusbar.notifications.new")}</span>
                    </Show>
                    <span class="notif-row__when" data-tip={new Date(row().at_ms).toLocaleString()}>
                        {whenText(row().at_ms, props.now)}
                    </span>
                </div>
                <Show when={row().text || row().message_key}>
                    <div class="notif-row__text" data-open={open() ? "" : undefined} onClick={() => setOpen(!open())}>
                        {row().message_key ? <PlaceText k={row().message_key} params={params(row())} via="toast" /> : row().text}
                    </div>
                </Show>
                <div class="notif-row__foot">
                    <span class="notif-row__source">{sourceLabel(row().source)}</span>
                    <Show when={action()}>
                        {(a) => (
                            <Button density="compact" variant="chrome" class="notif-row__action" onClick={() => act(a())}>
                                {t(durableLabelKey(a()))}
                            </Button>
                        )}
                    </Show>
                </div>
            </div>
            <CloseButton size="sm" class="notif-row__remove" label={t("statusbar.notifications.remove")} onClick={() => removeHistoryRow(row().id)} />
        </li>
    );
}

const EMPTY: Record<HistoryFilter, string> = {
    all: "statusbar.notifications.empty",
    unread: "statusbar.notifications.emptyUnread",
    errors: "statusbar.notifications.emptyErrors",
};

/** A row that names a pane asks srv whether it is still there; an answer of "gone" hides the row's button. */
function watchPaneTargets(): void {
    // Tracked as one memo over just the pane ids the rows name: a row change that leaves that set unchanged
    // (marking a row read, say) neither re-runs the effect nor re-asks srv whether the panes are still there.
    const paneIds = createMemo(
        () =>
            historyRows()
                .flatMap((r) => {
                    const a = parseDurableAction(r.action);
                    return a?.kind === "open-pane" ? [a.blockId] : [];
                })
                .join("\n"),
        "",
        { equals: (a, b) => a === b },
    );
    createEffect(
        on(paneIds, (joined) => {
            if (joined) void checkPaneTargets(joined.split("\n"));
        }),
    );
}

export function NotificationsPanel(props: { anchor: PopoverAnchor; onClose: () => void }): JSX.Element {
    const [filter, setFilter] = createSignal<HistoryFilter>("all");
    const [asking, setAsking] = createSignal(false);
    // The rows that were unread when the list was first read: they are "new" until the panel closes.
    const [fresh, setFresh] = createSignal<ReadonlySet<string>>(new Set());
    const [now, setNow] = createSignal(Date.now());
    let freshTaken = false;
    onMount(() => {
        setHistoryPanelOpen(true);
        void loadHistory().then(() => {
            if (freshTaken) return;
            freshTaken = true;
            setFresh(new Set(historyRows().filter((r) => r.state === "unread").map((r) => r.id)));
        });
        const timer = setInterval(() => setNow(Date.now()), 30_000);
        onCleanup(() => clearInterval(timer));
    });
    onCleanup(() => {
        setHistoryPanelOpen(false);
        void markHistoryRead();
    });
    watchPaneTargets();
    const shown = createMemo(() => filterRows(historyRows(), filter()));
    const unread = () => historyRows().filter((r) => r.state === "unread").length;
    const errors = () => historyRows().filter((r) => r.type === "error").length;
    const count = (f: HistoryFilter) => (f === "unread" ? unread() : f === "errors" ? errors() : 0);
    return (
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-end"
            fitHeight
            onDismiss={props.onClose}
            class="attention-list notif-panel"
            role="dialog"
            aria-label={t("statusbar.notifications.title")}
            style={{ width: "min(380px, calc((100vw - 16px) / var(--zoomfactor)))" }}
        >
            <div class="attention-list-header">
                <span class="attention-list-title">{t("statusbar.notifications.title")}</span>
                <span class="notif-panel__actions">
                    <Button density="compact" variant="chrome" onClick={() => markHistoryRead().then(loadHistory)} disabled={unread() === 0}>
                        {t("statusbar.notifications.markAllRead")}
                    </Button>
                    <Button density="compact" variant="chrome" onClick={() => setAsking(true)} disabled={historyRows().length === 0}>
                        {t("statusbar.notifications.clear")}
                    </Button>
                </span>
            </div>
            <NoticesSection onClose={props.onClose} />
            <Show
                when={!asking()}
                fallback={
                    <div class="notif-panel__ask" role="alertdialog" aria-label={t("statusbar.notifications.clear")}>
                        <span>{t("statusbar.notifications.clearAsk", { count: historyRows().length })}</span>
                        <span class="notif-panel__ask-buttons">
                            <Button
                                density="compact"
                                tone="danger"
                                onClick={() => {
                                    setAsking(false);
                                    void clearHistory();
                                }}
                            >
                                {t("statusbar.notifications.clearConfirm")}
                            </Button>
                            <Button density="compact" variant="chrome" onClick={() => setAsking(false)}>
                                {t("statusbar.notifications.clearKeep")}
                            </Button>
                        </span>
                    </div>
                }
            >
                <div class="notif-panel__filters" role="group" aria-label={t("statusbar.notifications.filters")}>
                    <For each={["all", "unread", "errors"] as HistoryFilter[]}>
                        {(f) => (
                            <Button
                                density="compact"
                                variant="chrome"
                                class="notif-panel__filter"
                                aria-pressed={filter() === f}
                                data-active={filter() === f ? "" : undefined}
                                onClick={() => setFilter(f)}
                            >
                                {t(`statusbar.notifications.filter.${f}`)}
                                <Show when={count(f) > 0}> {count(f)}</Show>
                            </Button>
                        )}
                    </For>
                </div>
                <Show when={shown().length > 0} fallback={<div class="attention-list-empty">{historyLoaded() ? t(EMPTY[filter()]) : ""}</div>}>
                    <ul class="attention-list-rows notif-panel__rows" aria-label={t("statusbar.notifications.listLabel")}>
                        <For each={shown()}>{(row) => <RowView row={row} fresh={fresh().has(row.id)} now={now()} onClose={props.onClose} />}</For>
                    </ul>
                </Show>
            </Show>
        </AnchoredPopover>
    );
}
