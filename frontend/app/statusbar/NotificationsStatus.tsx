// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The status bar's notifications item (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §3): one bell that opens the
 * history of toasts. The badge counts what is unread (99 and more is `99+`); the bell turns red while an unread error is kept and
 * amber for an unread warning. It never asks for attention itself: no sound, no motion, no toast. A narrow bar keeps it while
 * anything is unread (`slotDropAt`).
 */
import { createEffect, createSignal, on, onCleanup, onMount, Show, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";
import { noticePanelRequest, openNotices } from "@/app/notification/notices";
import { badgeText, historyBadge, startHistoryBadge } from "./notification-history-view";
import { NotificationsPanel } from "./NotificationsPanel";
import { StatusChip } from "./StatusChip";

/** The tip and the accessible name: how many are unread, or just the item's name. */
export function notificationsTip(unread: number): string {
    return unread > 0 ? t("statusbar.notifications.tipUnread", { count: unread }) : t("statusbar.notifications.tip");
}

export const NotificationsStatus = (): JSX.Element => {
    onMount(startHistoryBadge);
    const [open, setOpen] = createSignal(false);
    // The toast at start has a button that opens the list.
    createEffect(on(noticePanelRequest, (_, before) => before !== undefined && setOpen(true)));
    let root: HTMLSpanElement | undefined;
    // A narrow bar can hide the item while its panel is open; the panel has no anchor then and would jump to a corner.
    const watchAnchor = (el: HTMLSpanElement) => {
        root = el;
        if (typeof ResizeObserver === "undefined") return;
        const watch = new ResizeObserver(() => {
            if (el.getClientRects().length === 0) setOpen(false);
        });
        watch.observe(el);
        onCleanup(() => watch.disconnect());
    };
    // What waits for the person: the toasts not yet seen, and the notices to review.
    const unread = () => historyBadge().unread + openNotices().length;
    return (
        <span ref={watchAnchor} class="status-notifications-anchor">
            <StatusChip
                class="status-notifications"
                data-worst={historyBadge().worst || undefined}
                data-tip={notificationsTip(unread())}
                aria-label={notificationsTip(unread())}
                aria-haspopup="dialog"
                aria-expanded={open()}
                data-testid="status-notifications"
                onClick={() => setOpen(!open())}
            >
                <i class="fa-solid fa-bell status-icon" aria-hidden="true" />
                <Show when={unread() > 0}>
                    <span class="status-notifications__badge" data-testid="status-notifications-badge" aria-hidden="true">
                        {badgeText(unread())}
                    </span>
                </Show>
            </StatusChip>
            <Show when={open()}>
                <NotificationsPanel anchor={root} onClose={() => setOpen(false)} />
            </Show>
        </span>
    );
};

NotificationsStatus.displayName = "NotificationsStatus";
