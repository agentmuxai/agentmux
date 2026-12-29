// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * "To review" (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §5, §6): the notices that are open, on top of the
 * notifications panel. Each has its words, a button that goes to the place, Snooze (a day, a week, until the next update) and
 * Dismiss (never again for what it names). Snooze asks inline: a short row of choices, never a menu over the window.
 */
import { createSignal, For, Show, type JSX } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { runDurableAction } from "@/app/notification/durable-action";
import { dismissNotice, openNotices, snoozeNotice } from "@/app/notification/notices";
import type { Notice, SnoozeChoice } from "@/app/notification/notice-checks";
import { focusWhenRendered } from "@/util/focusutil";

const CHOICE_KEY: Record<SnoozeChoice, string> = {
    "1d": "notices.snooze.day",
    "1w": "notices.snooze.week",
    version: "notices.snooze.version",
};

function NoticeCard(props: { notice: Notice; onClose: () => void }): JSX.Element {
    const [snoozing, setSnoozing] = createSignal(false);
    let buttons: HTMLDivElement | undefined;
    // The button that was pressed is replaced by the other row, so focus goes to the new row's first button, not the page.
    const toggle = (on: boolean) => {
        setSnoozing(on);
        focusWhenRendered(() => buttons?.querySelector<HTMLElement>("button"));
    };
    const n = () => props.notice;
    // Going to the place gets the panel out of its way, as a row's button does.
    const go = () => {
        props.onClose();
        return runDurableAction(n().action);
    };
    return (
        <li class="notif-review__card" data-severity={n().severity} data-testid="notice-card" data-key={n().key}>
            <div class="notif-review__title">{t(n().titleKey, n().params)}</div>
            <div class="notif-review__text">{t(n().messageKey, n().params)}</div>
            <div class="notif-review__buttons" ref={buttons}>
                <Show
                    when={!snoozing()}
                    fallback={
                        <>
                            <For each={n().snooze}>
                                {(choice) => (
                                    <Button density="compact" variant="chrome" class="notif-panel__filter" onClick={() => snoozeNotice(n().key, choice)}>
                                        {t(CHOICE_KEY[choice])}
                                    </Button>
                                )}
                            </For>
                            <Button density="compact" variant="chrome" class="notif-panel__filter" onClick={() => toggle(false)}>
                                {t("notices.snooze.cancel")}
                            </Button>
                        </>
                    }
                >
                    <Button density="compact" onClick={go}>
                        {n().action.kind === "cloud-sign-in" ? t("statusbar.notifications.action.cloud-sign-in") : t("notices.open")}
                    </Button>
                    <Show when={n().snooze.length > 0}>
                        <Button density="compact" variant="chrome" class="notif-panel__filter" onClick={() => toggle(true)}>
                            {t("notices.snooze")}
                        </Button>
                    </Show>
                    <Button density="compact" variant="chrome" class="notif-panel__filter" onClick={() => dismissNotice(n().key)}>
                        {t("notices.dismiss")}
                    </Button>
                </Show>
            </div>
        </li>
    );
}

/** The open notices; nothing while there are none. */
export function NoticesSection(props: { onClose: () => void }): JSX.Element {
    return (
        <Show when={openNotices().length > 0}>
            <section class="notif-review" aria-label={t("notices.section")}>
                <div class="notif-review__heading">{t("notices.section")}</div>
                <ul class="notif-review__list">
                    <For each={openNotices()}>{(notice) => <NoticeCard notice={notice} onClose={props.onClose} />}</For>
                </ul>
            </section>
        </Show>
    );
}
