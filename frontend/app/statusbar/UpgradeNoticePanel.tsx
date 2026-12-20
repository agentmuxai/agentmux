// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * UpgradeNoticePanel: the notice of an upgrade that did not finish, inside the update chip's popover
 * (SPEC_UNATTENDED_UPGRADES_NEVER_WAIT_ON_A_PERSON_2026_12_20.md §4). A panel in the element that shows it, never a modal:
 * Try again (or the installer's download link) and Dismiss. The version panel shows the same notice as a row
 * (maintenance-table.ts).
 */

import { createSignal, For, Show, type JSX } from "solid-js";
import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { noticeView } from "./upgrade-notice";

/** The notice and its buttons; nothing when there is no notice. */
export const UpgradeNoticePanel = (): JSX.Element => {
    const [error, setError] = createSignal<string | null>(null);
    const run = async (what: () => unknown) => {
        setError(null);
        try {
            await what();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    return (
        <Show when={noticeView()}>
            {(view) => (
                <div class="update-popover-notice" role="group" aria-label={t("upgradeNotice.label")}>
                    <div class="update-popover-note">{view().text}</div>
                    <Show when={error()}>
                        <div class="update-popover-error">{error()}</div>
                    </Show>
                    <div class="update-popover-actions">
                        <For each={view().actions}>
                            {(action) => (
                                <Button density="compact" tone={action.primary ? "accent" : undefined} disabled={action.disabled} onClick={() => void run(action.onClick)}>
                                    {action.label}
                                </Button>
                            )}
                        </For>
                    </div>
                </div>
            )}
        </Show>
    );
};

/** The popover the chip opens when there is a notice and no staged release to restart into. */
export const UpgradeNoticePopover = (props: { anchor: PopoverAnchor; onClose: () => void }): JSX.Element => (
    <AnchoredPopover
        anchor={props.anchor}
        placement="top-end"
        fitHeight
        onDismiss={props.onClose}
        operatorOnly
        class="update-popover"
        role="dialog"
        aria-label={t("upgradeNotice.label")}
        style={{ width: "320px" }}
    >
        <div class="update-popover-title">{t("upgradeNotice.label")}</div>
        <UpgradeNoticePanel />
    </AnchoredPopover>
);
