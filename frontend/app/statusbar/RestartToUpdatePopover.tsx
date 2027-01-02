// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * RestartToUpdatePopover: what the status bar's "Restart to update" chip opens
 * once srv has downloaded, verified and staged the newer release by itself
 * (`update/auto.rs`). What's new, Restart now, Later. Restart now is the same
 * request as the version panel's Upgrade & restart: srv waits for agents to
 * finish their turn, then the launcher restarts with no dialog of its own: the
 * click is the consent.
 *
 * While srv waits, the panel names who it waits for and offers Cancel and
 * Restart anyway; once the wait ends the restart starts by itself and the
 * panel says "Restarting into v<version>" (and on a .deb or .rpm install that the system may ask for a
 * password). A wait for nobody is never shown: it is not a
 * wait.
 * docs/specs/SPEC_BACKGROUND_UPDATES_ONE_CLICK_RESTART_2026_11_03.md §4.3.
 */

import { createEffect, createSignal, For, Show, type JSX } from "solid-js";
import { AnchoredPopover, type PopoverAnchor } from "@/app/element/anchored-popover";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { unlockMuxBusKeyring } from "@/app/view/accounts/muxbus-keyring-unlock";
import { cancelUpgrade, releaseDownload, releaseNotesUrl, stagedRelease, upgradeAndRestart, viaPackage } from "@/store/app-update";
import { openLink } from "@/store/global";
import { UpgradeNoticePanel } from "./UpgradeNoticePanel";
import { restartingLine, updateWait } from "./update-wait";

interface RestartToUpdatePopoverProps {
    anchor: PopoverAnchor;
    onClose: () => void;
}

let saidWaitsForNobody = false;

/** srv said it waits, and named nobody: said once, with what srv sent, so the cause can be found. */
function noteWaitForNobody(): void {
    if (saidWaitsForNobody) return;
    saidWaitsForNobody = true;
    console.warn("[update] the restart is waiting, but for nobody; showing Restart now.", JSON.stringify(releaseDownload()));
}

export const RestartToUpdatePopover = (props: RestartToUpdatePopoverProps): JSX.Element => {
    const staged = () => stagedRelease();
    const [error, setError] = createSignal<string | null>(null);
    const run = async (what: () => Promise<void>) => {
        setError(null);
        try {
            await what();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    /** Who the restart waits for; null when it isn't waiting, or waits for nobody. */
    const wait = () => {
        const s = staged();
        return s?.state === "waiting" ? updateWait(s.waitingOn, s.waitingFor) : null;
    };
    const restarting = () => staged()?.state === "restarting";
    createEffect(() => {
        if (staged()?.state === "waiting" && !wait()) noteWaitForNobody();
    });

    return (
        <AnchoredPopover
            anchor={props.anchor}
            placement="top-end"
            fitHeight
            onDismiss={props.onClose}
            operatorOnly
            class="update-popover"
            role="dialog"
            aria-label={t("restartPopover.label")}
            style={{ width: "320px" }}
        >
            <div class="update-popover-title">{t("restartPopover.ready", { version: staged()?.version ?? "" })}</div>
            <div class="update-popover-note">
                {t("restartPopover.note")}
            </div>
            <Show when={wait()}>
                <For each={wait()!.lines}>{(line) => <div class="update-popover-wait">{line}</div>}</For>
                <div class="update-popover-note">{t("restartPopover.thenNote", { interrupts: wait()!.interrupts })}</div>
                <Show when={wait()!.keyring}>
                    <div class="update-popover-actions">
                        <Button density="compact" tone="accent" onClick={() => run(async () => void (await unlockMuxBusKeyring()))}>
                            {t("muxbusDelivery.unlock")}
                        </Button>
                    </div>
                </Show>
                <Show when={wait()!.terminal && staged()!.stopping.length > 0}>
                    <div class="update-popover-note">{t("maintenanceRows.alsoStops")}</div>
                    <For each={staged()!.stopping}>{(line) => <div class="update-popover-wait">{line}</div>}</For>
                </Show>
            </Show>
            <Show when={restarting()}>
                <div class="update-popover-wait">{restartingLine(staged()?.version, viaPackage())}</div>
            </Show>
            <Show when={error()}>
                <div class="update-popover-error">{error()}</div>
            </Show>
            <UpgradeNoticePanel />
            <div class="update-popover-actions">
                <Button density="compact" onClick={() => void openLink(releaseNotesUrl(staged()?.version))}>
                    {t("restartPopover.whatsNew")}
                </Button>
                <Show when={!restarting()}>
                    <Show
                        when={wait()}
                        fallback={
                            <>
                                <Button density="compact" onClick={props.onClose}>
                                    {t("restartPopover.later")}
                                </Button>
                                <Button density="compact" tone="accent" onClick={() => run(() => upgradeAndRestart(false))}>
                                    {t("restartPopover.restartNow")}
                                </Button>
                            </>
                        }
                    >
                        <Button density="compact" onClick={() => run(cancelUpgrade)}>
                            {t("restartPopover.cancel")}
                        </Button>
                        {/* Not highlighted when going ahead loses unsaved changes, stops a command or leaves the keyring locked. */}
                        <Button density="compact" tone={wait()?.unsaved || wait()?.terminal || wait()?.keyring ? undefined : "accent"} onClick={() => run(() => upgradeAndRestart(true))}>
                            {t("restartPopover.restartAnyway")}
                        </Button>
                    </Show>
                </Show>
            </div>
        </AnchoredPopover>
    );
};
