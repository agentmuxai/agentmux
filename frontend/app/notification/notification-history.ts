// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The window's side of the history of toasts (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §4): each toast
 * `pushNotification` raises is sent to srv as one row, fire and forget, and the toast shows at once whatever the answer. While
 * srv cannot be reached, or the window has not yet started the history (`startNotificationHistory`, once its connection is
 * up), the rows wait in a queue of 50 (the oldest goes first past that) and are sent in order when it can.
 * A toast the person closes with its X or acts on is read at once; one that goes by on its own stays unread.
 *
 * This file imports only types, and srv's client is loaded when a row is first sent: the toast store imports this file, and the
 * client imports the toast store.
 */

import { isConnectionLost } from "@/app/store/connection-lost";
import type { NotificationRow } from "@/types/rpc/NotificationRow";
import { durableActionJson } from "./durable-action";

/** The most rows that wait for srv. */
export const MAX_QUEUED_ROWS = 50;

/** How long to wait before sending the queue again after srv could not be reached. */
export const RETRY_MS = 15_000;

/** How many times srv may refuse one row before it is dropped, so a row srv keeps rejecting cannot block the queue. */
export const MAX_RECORD_ATTEMPTS = 10;

/** What the history asks of srv; the default is the generated RPC client. */
export type HistoryApi = {
    record: (row: NotificationRow) => Promise<unknown>;
    markRead: (ids: string[]) => Promise<unknown>;
};

const liveApi: HistoryApi = {
    record: async (row) => {
        const [{ RpcApi }, { TabRpcClient }] = await Promise.all([import("@/app/store/rpc-api"), import("@/app/store/rpc-util")]);
        return RpcApi.NotificationsRecordCommand(TabRpcClient, row);
    },
    markRead: async (ids) => {
        const [{ RpcApi }, { TabRpcClient }] = await Promise.all([import("@/app/store/rpc-api"), import("@/app/store/rpc-util")]);
        return RpcApi.NotificationsMarkReadCommand(TabRpcClient, { ids });
    },
};

let api: HistoryApi = liveApi;
let queue: NotificationRow[] = [];
/** The ids read before srv had their row (the one being sent, or one still waiting): they are marked read once it has. */
const readEarly = new Set<string>();
/** How many times srv has refused each waiting row's id. */
const attempts = new Map<string, number>();
let sending = false;
let started = false;
let retryTimer: ReturnType<typeof setTimeout> | undefined;

/** The row a toast becomes. `at_ms` is when it was raised, in this window's clock. */
export function rowOf(n: NotificationType, nowMs: number): NotificationRow {
    return {
        id: n.id ?? "",
        at_ms: nowMs,
        source: n.source ?? "app",
        type: n.type ?? "info",
        icon: n.icon ?? "",
        title: n.title ?? "",
        text: n.message ?? "",
        message_key: n.messageKey ?? "",
        message_params: n.messageParams ? JSON.stringify(n.messageParams) : "",
        action: durableActionJson(n.durableAction),
        state: "unread",
    };
}

/** Whether a toast is a record: it has an id and its sender did not say it is not. */
export function isRecorded(n: Pick<NotificationType, "id" | "history">): boolean {
    return !!n.id && n.history !== false;
}

/** Whether srv itself refused this row, as opposed to the call not getting through (an `EC-` engine error, as chat-client-rpc reads it). */
function srvRefused(error: unknown): boolean {
    const message = error instanceof Error ? error.message : String(error);
    return !message.startsWith("EC-") && !isConnectionLost(message);
}

function scheduleRetry(): void {
    if (retryTimer !== undefined) return;
    retryTimer = setTimeout(() => {
        retryTimer = undefined;
        void flush();
    }, RETRY_MS);
}

/** Send what waits, in order, one row at a time; stops at the first that srv does not take and tries again later.
 *  A row srv refuses `MAX_RECORD_ATTEMPTS` times is dropped instead, so one bad row cannot block the rest forever. */
export async function flush(): Promise<void> {
    if (sending || !started) return;
    sending = true;
    try {
        while (queue.length > 0) {
            const row = queue[0];
            try {
                await api.record(row);
            } catch (e) {
                // Only srv's own refusals count toward the bound: a call that did not get through (srv away, an
                // engine timeout) is retried without limit, so a long outage cannot spend a row's attempts.
                if (!srvRefused(e)) {
                    scheduleRetry();
                    return;
                }
                const refused = (attempts.get(row.id) ?? 0) + 1;
                if (refused < MAX_RECORD_ATTEMPTS) {
                    attempts.set(row.id, refused);
                    scheduleRetry();
                    return;
                }
                attempts.delete(row.id);
                readEarly.delete(row.id);
                queue = queue.filter((q) => q !== row);
                continue;
            }
            attempts.delete(row.id);
            queue = queue.filter((q) => q !== row);
            if (readEarly.delete(row.id)) {
                void api.markRead([row.id]).catch(() => undefined);
            }
        }
    } finally {
        sending = false;
    }
}

let recording: () => boolean = () => true;

/** The setting `notify:history` (default on): while it says no, a toast is not kept. What is there stays. */
export function setHistoryRecording(on: () => boolean): void {
    recording = on;
}

/** Keep a toast in the history. A toast raised again under an id still waiting replaces the waiting row. */
export function recordNotification(n: NotificationType, nowMs: number = Date.now()): void {
    if (!isRecorded(n) || !recording()) return;
    const row = rowOf(n, nowMs);
    // The row being sent is not replaced (it may already be on its way); the newer one waits behind it and replaces it in srv.
    const waiting = queue.findIndex((q, i) => q.id === row.id && !(i === 0 && sending));
    if (waiting >= 0) queue.splice(waiting, 1);
    attempts.delete(row.id);
    queue.push(row);
    while (queue.length > MAX_QUEUED_ROWS) {
        const dropped = queue.findIndex((_, i) => !(i === 0 && sending));
        readEarly.delete(queue[dropped].id);
        attempts.delete(queue[dropped].id);
        queue.splice(dropped, 1);
    }
    void flush();
}

/** The person closed a toast with its X or acted on it: its row is read. */
export function markNotificationRead(n: Pick<NotificationType, "id" | "history">): void {
    if (!isRecorded(n)) return;
    const id = n.id as string;
    const waiting = queue.filter((q) => q.id === id);
    if (waiting.length > 0) {
        for (const q of waiting) q.state = "read";
        readEarly.add(id);
        return;
    }
    void api.markRead([id]).catch(() => undefined);
}

/** The window's connection to srv is up: send what waited, and send each row as it comes. */
export function startNotificationHistory(): void {
    started = true;
    void flush();
}

/** The person acted on the toast with this id, which is in `list`. */
export function markReadById(list: readonly Pick<NotificationType, "id" | "history">[], id: string): void {
    const toast = list.find((n) => n.id === id);
    if (toast) markNotificationRead(toast);
}

/** For tests: replace srv's client, and forget what waits. */
export function resetNotificationHistory(replacement?: HistoryApi): void {
    api = replacement ?? liveApi;
    queue = [];
    recording = () => true;
    readEarly.clear();
    attempts.clear();
    sending = false;
    started = false;
    if (retryTimer !== undefined) clearTimeout(retryTimer);
    retryTimer = undefined;
}

/** For tests: the rows that wait. */
export function queuedRows(): readonly NotificationRow[] {
    return queue;
}
