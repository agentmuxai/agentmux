// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Flash errors / notifications — split out of global.ts (see global.ts's
// "Flash errors / notifications" section for the original context).
// Re-exported from global.ts for backward-compat (97 files import from that
// module).

import { createSignal } from "solid-js";
import { markNotificationRead, recordNotification } from "@/app/notification/notification-history";
import { withToastLifetime } from "@/app/notification/toast-live";

const [flashErrors, setFlashErrors] = createSignal<FlashErrorType[]>([]);
export { flashErrors };
export const [notifications, setNotifications] = createSignal<NotificationType[]>([]);
export const [notificationPopoverMode] = createSignal(false);

export function pushFlashError(ferr: FlashErrorType) {
    if (ferr.expiration == null) ferr.expiration = Date.now() + 5000;
    ferr.id = crypto.randomUUID();
    setFlashErrors((prev) => [...prev, ferr]);
    // An error that goes by on its own is kept as one (the history's `app` source).
    recordNotification({ id: ferr.id, icon: ferr.icon, title: ferr.title, message: ferr.message, timestamp: "", type: "error" });
}

/** The most toasts kept at once; past it the oldest ordinary one goes first,
 *  a persistent one (it stays until closed) only when nothing else is left. */
export const MAX_KEPT_NOTIFICATIONS = 20;

function addOrUpdateNotification(notif: NotificationType) {
    setNotifications((prev) => capNotifications([...prev.filter((n) => n.id !== notif.id), notif]));
}

/** `list` trimmed to `MAX_KEPT_NOTIFICATIONS`, oldest ordinary toasts first. */
export function capNotifications(list: NotificationType[]): NotificationType[] {
    let over = list.length - MAX_KEPT_NOTIFICATIONS;
    if (over <= 0) return list;
    const kept = list.filter((n) => n.persistent || over-- <= 0);
    return kept.slice(-MAX_KEPT_NOTIFICATIONS);
}

export function pushNotification(notif: NotificationType) {
    if (!notif.id && notif.persistent) return;
    notif.id = notif.id ?? crypto.randomUUID();
    addOrUpdateNotification(withToastLifetime(notif, Date.now()));
    recordNotification(notif);
}

export function removeNotificationById(id: string) {
    setNotifications((prev) => prev.filter((n) => n.id !== id));
}

export function removeFlashError(id: string) {
    // A flash error has no close button of its own: leaving the screen (expiry, once it is no longer hovered) is
    // its dismissal, and it sat on screen meanwhile, so its history row is read as a toast closed with its X is.
    // Without this nothing ever marks it read and dismissed errors count as unread forever.
    const ferr = flashErrors().find((f) => f.id === id);
    if (ferr) markNotificationRead(ferr);
    setFlashErrors((prev) => prev.filter((ferr) => ferr.id !== id));
}

