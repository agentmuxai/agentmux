// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the notifications item shows (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §3 to §5): the unread count
 * and the worst unread type for the badge, kept from srv's `notifications:changed` so nothing is polled, and the list itself,
 * read only when the panel opens (and again on a change while it is open).
 */
import { createSignal } from "solid-js";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { NotificationRow } from "@/types/rpc/NotificationRow";
import type { NotificationsUnread } from "@/types/rpc/NotificationsUnread";

type HistoryBadge = { unread: number; worst: "error" | "warning" | "" };
export type HistoryFilter = "all" | "unread" | "errors";

const NONE: HistoryBadge = { unread: 0, worst: "" };

const [badge, setBadge] = createSignal<HistoryBadge>(NONE);
const [rows, setRows] = createSignal<NotificationRow[]>([]);
const [loaded, setLoaded] = createSignal(false);

/** The unread count and the worst unread type. Reactive. */
export const historyBadge = badge;
/** The list, newest first, as it was last read. Reactive. */
export const historyRows = rows;
/** Whether the list has been read since the panel opened. Reactive. */
export const historyLoaded = loaded;

let started = false;
let panelOpen = false;

/** A count shown in the badge: 99 and more is `99+`. */
export function badgeText(n: number): string {
    return n > 99 ? "99+" : String(n);
}

function badgeOf(answer: NotificationsUnread | undefined | null): HistoryBadge {
    if (!answer) return NONE;
    const worst = answer.worst === "error" || answer.worst === "warning" ? answer.worst : "";
    return { unread: Math.max(0, Math.floor(answer.unread ?? 0)), worst };
}

/** The worst unread type among `list`, as srv says it. */
export function worstOf(list: readonly NotificationRow[]): HistoryBadge["worst"] {
    const unread = list.filter((r) => r.state === "unread");
    if (unread.some((r) => r.type === "error")) return "error";
    return unread.some((r) => r.type === "warning") ? "warning" : "";
}

/** The rows a filter shows. */
export function filterRows(list: readonly NotificationRow[], filter: HistoryFilter): NotificationRow[] {
    if (filter === "unread") return list.filter((r) => r.state === "unread");
    if (filter === "errors") return list.filter((r) => r.type === "error");
    return [...list];
}

/** Read the list: the panel's rows, and the badge from them. */
export async function loadHistory(): Promise<void> {
    try {
        const answer = await RpcApi.NotificationsListCommand(TabRpcClient, {});
        setRows(answer?.rows ?? []);
        setBadge({ unread: answer?.unread ?? 0, worst: worstOf(answer?.rows ?? []) });
        setLoaded(true);
    } catch {
        // The bar works without this item: what was last read stays.
    }
}

/** The panel opens or closes: while it is open a change to the list is read again at once. */
export function setHistoryPanelOpen(open: boolean): void {
    panelOpen = open;
    if (!open) setLoaded(false);
}

/** Starts the badge, once for the window's life: one read for the count, then `notifications:changed` keeps it. */
export function startHistoryBadge(): void {
    if (started) return;
    started = true;
    // The list is small and local; the badge's colour needs the types of the unread rows, so it is the one read.
    const read = () =>
        void RpcApi.NotificationsListCommand(TabRpcClient, {})
            .then((answer) => setBadge({ unread: answer?.unread ?? 0, worst: worstOf(answer?.rows ?? []) }))
            .catch(() => undefined);
    read();
    // A change made while the connection was down was announced to nobody.
    onReconnectRefresh(() => {
        read();
        if (panelOpen) void loadHistory();
    });
    onMuxEvent(WpsEvent.NotificationsChanged, (payload) => {
        setBadge(badgeOf(payload));
        if (panelOpen) void loadHistory();
    });
}

/** The rows with these ids are read (every row without `ids`). */
export async function markHistoryRead(ids?: string[]): Promise<void> {
    try {
        setBadge(badgeOf(await RpcApi.NotificationsMarkReadCommand(TabRpcClient, ids ? { ids } : {})));
    } catch {
        // Marked again the next time the panel closes.
    }
}

/** One row goes. */
export async function removeHistoryRow(id: string): Promise<void> {
    setRows((list) => list.filter((r) => r.id !== id));
    try {
        setBadge(badgeOf(await RpcApi.NotificationsRemoveCommand(TabRpcClient, { id })));
    } catch {
        void loadHistory();
    }
}

/** Every row goes. */
export async function clearHistory(): Promise<void> {
    setRows([]);
    try {
        setBadge(badgeOf(await RpcApi.NotificationsClearCommand(TabRpcClient)));
    } catch {
        void loadHistory();
    }
}
