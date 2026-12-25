// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * MuseSandboxBanner: one line above a Muse Code agent's composer when its Windows sandbox setup has not run, with the
 * button that runs the one-time setup in a terminal pane. The same store and flow as the Create panel's notice, so the
 * two always agree; the banner clears itself when the setup ends. Only Windows has a setup; elsewhere it renders nothing.
 */

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { remoteTargetOf } from "@/app/store/remote-pane-guard";
import { srvOnWindows } from "@/app/store/srv-info";
import { createEffect, createMemo, createSignal, onCleanup, Show, type JSX } from "solid-js";
import { museSandboxState, refreshMuseSandbox, watchMuseSandboxUntilReady } from "../defaults/muse-sandbox-store";
import { runMuseSandboxSetup } from "../flows/run-muse-sandbox-setup";

export function MuseSandboxBanner(props: { providerId: string; meta?: Record<string, unknown> }): JSX.Element {
    // A watched remote pane's provider is on another computer: this computer's sandbox state says nothing about it,
    // and the setup button would open a local terminal for the wrong machine. The memo keeps the effect from re-running
    // on each new meta object when local vs. remote has not changed.
    const isLocal = createMemo(() => remoteTargetOf(props.meta) === null);
    createEffect(() => {
        if (srvOnWindows() && props.providerId === "muse" && isLocal()) void refreshMuseSandbox();
    });
    // The button stays off while the setup pane is open: a second click would start a second setup and a second
    // administrator prompt. Check again turns it back on for a prompt that was declined.
    const [opened, setOpened] = createSignal(false);
    let stopWatching: (() => void) | undefined;
    onCleanup(() => stopWatching?.());
    const setup = async () => {
        if (!(await runMuseSandboxSetup())) return;
        setOpened(true);
        stopWatching?.();
        stopWatching = watchMuseSandboxUntilReady();
    };
    const checkAgain = () => {
        setOpened(false);
        stopWatching?.();
        void refreshMuseSandbox();
    };
    const show = () => srvOnWindows() && props.providerId === "muse" && isLocal() && museSandboxState() === "setup_required";
    return (
        <Show when={show()}>
            <div class="agent-muse-sandbox-banner" data-testid="muse-sandbox-banner">
                <span class="agent-muse-sandbox-label">
                    {opened() ? t("museSandbox.bannerRunning") : t("museSandbox.bannerLine")}
                </span>
                <Button
                    density="compact"
                    tone="quiet"
                    icon="shield-halved"
                    disabled={opened()}
                    onClick={setup}
                    data-testid="muse-sandbox-banner-setup"
                >
                    {t("museSandbox.setup")}
                </Button>
                <Show when={opened()}>
                    <Button
                        density="compact"
                        variant="chrome"
                        icon="rotate"
                        onClick={checkAgain}
                        data-testid="muse-sandbox-banner-check-again"
                    >
                        {t("museSandbox.checkAgain")}
                    </Button>
                </Show>
            </div>
        </Show>
    );
}

MuseSandboxBanner.displayName = "MuseSandboxBanner";
