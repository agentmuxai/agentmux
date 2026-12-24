// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * MuseSandboxNotice: on a Muse Code agent's Create step, what Muse's own sandbox needs on this computer and whether it
 * needs administrator rights, said before the agent's shell fails. On Windows it first reads whether the setup has
 * already been done (the read-only `muse sandbox windows check`) and says so instead of asking; when it has not, it
 * carries the button that runs the one-time setup in a terminal pane (Windows asks for administrator approval there),
 * and a button to check again once the person has finished it; Create waits for the setup (muse-sandbox-store), and opens by itself
 * when the setup ends. On Linux and macOS there is nothing AgentMux can run for
 * the person, so it is the sentence alone. A panel in the element, never a modal.
 */

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { srvOnWindows } from "@/app/store/srv-info";
import { createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";
import { museSandboxNote } from "../defaults/muse-sandbox-note";
import { museSandboxState, refreshMuseSandbox, watchMuseSandboxUntilReady } from "../defaults/muse-sandbox-store";
import { runMuseSandboxSetup } from "../flows/run-muse-sandbox-setup";

function WindowsNotice(): JSX.Element {
    // The state is the app's one read of the check (muse-sandbox-store), a signal and never a resource: a resource read while
    // it loads suspends the pane's Suspense and swaps the whole Create panel for the pane's fallback for as long as the check
    // runs (up to ~15 s).
    onMount(() => void refreshMuseSandbox());
    // The setup button locks while its pane opens (the kit's Button holds until the promise settles) and stays off once
    // the pane has opened: a second click would start a second setup, and each one raises an administrator prompt.
    // Checking again turns it back on, for a setup that was cancelled at the prompt. While the setup runs the state is
    // read every few seconds, so Create opens by itself when it ends.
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
    return (
        <Show when={museSandboxState() !== "ready"} fallback={<p data-testid="muse-sandbox-ready">{t("museSandbox.ready")}</p>}>
            <p>{museSandboxNote()}</p>
            <Show when={museSandboxState() === "setup_required"}>
                <p data-testid="muse-sandbox-required">{opened() ? t("museSandbox.running") : t("museSandbox.required")}</p>
            </Show>
            <Button tone="quiet" icon="shield-halved" disabled={opened()} onClick={setup} data-testid="muse-sandbox-setup">
                {t("museSandbox.setup")}
            </Button>
            <Button tone="quiet" icon="rotate" onClick={checkAgain} data-testid="muse-sandbox-check-again">
                {t("museSandbox.checkAgain")}
            </Button>
        </Show>
    );
}

/**
 * `textOnly` is the sentence alone: on the Install step Muse is still being installed, and the setup button would start
 * a second install of it. The person still reads, before installing, what the sandbox will ask of them.
 */
export function MuseSandboxNotice(props: { textOnly?: boolean }): JSX.Element {
    return (
        <section class="agent-create-panel-text" data-testid="muse-sandbox-notice" aria-label={t("museSandbox.title")}>
            <Show when={srvOnWindows() && !props.textOnly} fallback={<p>{museSandboxNote()}</p>}>
                <WindowsNotice />
            </Show>
        </section>
    );
}
