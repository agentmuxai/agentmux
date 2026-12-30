// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { carryPaneScope } from "@/app/backdrop/overlay-scope";
import { fadeOutCopy } from "@/app/element/exit-copy";
import { useMotion } from "@/app/motion/solid";
import { Button } from "@/element/button";
import { PlaceText } from "@/element/PlaceLink";
import { CloseButton } from "@/element/ui";
import { makeIconClass } from "@/util/util";
import clsx from "clsx";
import { For, onCleanup, onMount, Show, type JSX } from "solid-js";
import { CopyDetailsButton, useCopyFeedback } from "./copy-details-button";

import { ToastCountdownLine, useToastHold } from "./toast-countdown";
import "./notificationitem.scss";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";

interface NotificationItemProps {
    notification: NotificationType;
    onRemove: (id: string) => void;
    /** Copies the toast (title, full message and debug details); resolves when it is on the clipboard. */
    onCopy: (id: string) => void | Promise<void>;
    onActionClick: (e: MouseEvent, action: NotificationActionType, id: string) => void;
    formatTimestamp: (timestamp: string) => string;
    isBubble: boolean;
    class?: string;
    onMouseEnter?: () => void;
    onMouseLeave?: () => void;
}

/** The pin on a toast that stays until it is closed. */
const PinBadge = (): JSX.Element => (
    <span class="pin-btn" {...tip(t("notificationItem.pinned"))} aria-label={t("notificationItem.pinned")}>
        <i class={makeIconClass("thumbtack", false)}></i>
    </span>
);

/**
 * A toast's coming and going. It slides in when it appears, and a copy of it fades out where it was when it goes (the
 * stack removes it at once, so the others close up without waiting). A toast about a pane (`debug.blockId`) that has a
 * backdrop is drawn in that pane's colours, on its overlay surface (SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md §7.4);
 * any other toast keeps the window's.
 */
function useToastLife(root: () => HTMLElement | undefined, blockId: string | undefined): void {
    const motion = useMotion();
    let stopScope: (() => void) | undefined;
    onMount(() => {
        const el = root();
        if (!el) return;
        stopScope = carryPaneScope(el, blockId);
        motion.enter(el, "slideY");
    });
    onCleanup(() => {
        const el = root();
        if (el) fadeOutCopy(el, "slideY", { fixed: true });
        stopScope?.(); // after the copy is made: the copy that fades out keeps the pane's colours
    });
}

/** A toast's message: the app's own string with its place links when it has one (`messageKey`), else its words as text. */
function ToastMessage(props: { notification: NotificationType }): JSX.Element {
    const n = props.notification;
    return (
        <Show when={n.message || n.messageKey}>
            <div class="notification-message">{n.messageKey ? <PlaceText k={n.messageKey} params={n.messageParams} via="toast" /> : n.message}</div>
        </Show>
    );
}

/** The toast's own buttons. One only the person may press carries why, and an agent driving the window leaves it. */
function ToastActions(props: {
    actions: NotificationActionType[] | undefined;
    onClick: (e: MouseEvent, action: NotificationActionType) => void;
}): JSX.Element {
    return (
        <Show when={props.actions && props.actions.length > 0}>
            <div class="notification-actions">
                <For each={props.actions}>
                    {(action) => (
                        <Button
                            onClick={(e) => props.onClick(e, action)}
                            className={clsx(action.color, "py-[4px] px-[8px] text-[13px] rounded-[4px]")}
                            disabled={action.disabled}
                            data-operator-only={action.operatorOnly}
                        >
                            {action.label}
                            <Show when={action.rightIcon}>
                                <i class={makeIconClass(action.rightIcon, false)}></i>
                            </Show>
                        </Button>
                    )}
                </For>
            </div>
        </Show>
    );
}

const NotificationItem = ({
    notification,
    onRemove,
    onCopy,
    onActionClick,
    formatTimestamp,
    isBubble,
    class: className,
    onMouseEnter,
    onMouseLeave,
}: NotificationItemProps): JSX.Element => {
    const { id, title, titleColor, icon, type, timestamp, persistent, actions } = notification;
    const color = type === "error" ? "red" : type === "warning" ? "yellow" : "green";
    const nIcon = icon ? icon : "bell";
    // Hovering and keyboard focus each pause the toast's expiry; it resumes only when neither holds. A toast with a
    // countdown closes itself when it runs out (a toast in the list, not a bubble, has none).
    const hold = useToastHold({
        countdownMs: isBubble ? notification.countdown : undefined,
        onRemove: () => onRemove(id),
        onHold: onMouseEnter,
        onRelease: onMouseLeave,
    });
    let root: HTMLDivElement | undefined;
    const { copied, copy } = useCopyFeedback(() => onCopy(id));
    if (isBubble) useToastLife(() => root, notification.debug?.blockId);

    const renderCloseButton = () => {
        if (!isBubble && persistent) {
            return (
                <span class="lock-btn" {...tip("Cannot be cleared")}>
                    <i class={makeIconClass("lock", false)}></i>
                </span>
            );
        }
        return (
            <CloseButton
                size="sm"
                class="close-btn"
                tooltip={false}
                onClick={(e) => {
                    e.stopPropagation();
                    onRemove(id);
                }}
            />
        );
    };

    return (
        <div
            ref={root}
            class={clsx(isBubble ? "notification-bubble" : "notification", className)}
            onMouseEnter={hold.hoverIn}
            onMouseLeave={hold.hoverOut}
            onFocusIn={hold.focusIn}
            onFocusOut={hold.focusOut}
            onClick={copy}
            onKeyDown={hold.keyDown}
        >
            {renderCloseButton()}
            <CopyDetailsButton copied={copied()} onCopy={copy} />
            <Show when={isBubble && persistent}>
                <PinBadge />
            </Show>
            <div class="notification-inner">
                <Show when={nIcon}>
                    <div class="notification-icon">
                        <i class={clsx(makeIconClass(nIcon, false), color)}></i>
                    </div>
                </Show>
                <div class="notification-text">
                    <Show when={title}>
                        <div class={clsx("notification-title", color)} style={{ color: titleColor }}>{title}</div>
                    </Show>
                    <Show when={timestamp && !isBubble}>
                        <div class="notification-timestamp">{formatTimestamp(timestamp)}</div>
                    </Show>
                    <ToastMessage notification={notification} />
                    <Show when={isBubble && notification.countdown}>
                        <ToastCountdownLine countdown={hold.countdown} />
                    </Show>
                    <ToastActions actions={actions} onClick={(e, action) => onActionClick(e, action, id)} />
                </div>
            </div>
        </div>
    );
};

export { NotificationItem };
