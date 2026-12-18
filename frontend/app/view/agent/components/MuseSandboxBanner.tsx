// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * MuseSandboxBanner: one line above a Muse Code agent's composer when its Windows sandbox setup has not run, with the
 * button that runs the one-time setup in a terminal pane. The same store and flow as the Create panel's notice, so the
 * two always agree; the banner clears itself when the setup ends. Only Windows has a setup; elsewhere it renders nothing.
 */

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { isWindows } from "@/util/platformutil";
import { createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";
import { museSandboxState, refreshMuseSandbox, watchMuseSandboxUntilReady } from "../defaults/muse-sandbox-store";
import { runMuseSandboxSetup } from "../flows/run-muse-sandbox-setup";

export function MuseSandboxBanner(props: { providerId: string }): JSX.Element {
    onMount(() => {
        if (isWindows() && props.providerId === "muse") void refreshMuseSandbox();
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
    const show = () => isWindows() && props.providerId === "muse" && museSandboxState() === "setup_required";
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
