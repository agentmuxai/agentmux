// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * MuseSandboxNotice: on a Muse Code agent's Create step, what Muse's own sandbox needs on this computer and whether it
 * needs administrator rights, said before the agent's shell fails. On Windows it first reads whether the setup has
 * already been done (the read-only `muse sandbox windows check`) and says so instead of asking; when it has not, it
 * carries the button that runs the one-time setup in a terminal pane (Windows asks for administrator approval there),
 * and a button to check again once the person has finished it. On Linux and macOS there is nothing AgentMux can run for
 * the person, so it is the sentence alone. A panel in the element, never a modal.
 */

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { isWindows } from "@/util/platformutil";
import { createResource, createSignal, Show, type JSX } from "solid-js";
import { museSandboxNote } from "../defaults/muse-sandbox-note";
import { readMuseSandboxState } from "../defaults/muse-sandbox-state";
import { runMuseSandboxSetup } from "../flows/run-muse-sandbox-setup";

function WindowsNotice(): JSX.Element {
    const [checks, setChecks] = createSignal(0);
    const [state] = createResource(checks, () => readMuseSandboxState());
    return (
        <Show when={state() !== "ready"} fallback={<p data-testid="muse-sandbox-ready">{t("museSandbox.ready")}</p>}>
            <p>{museSandboxNote()}</p>
            <Button tone="quiet" icon="shield-halved" onClick={() => runMuseSandboxSetup()} data-testid="muse-sandbox-setup">
                {t("museSandbox.setup")}
            </Button>
            <Button tone="quiet" icon="rotate" onClick={() => setChecks(checks() + 1)} data-testid="muse-sandbox-check-again">
                {t("museSandbox.checkAgain")}
            </Button>
        </Show>
    );
}

export function MuseSandboxNotice(): JSX.Element {
    return (
        <section class="agent-create-panel-text" data-testid="muse-sandbox-notice" aria-label={t("museSandbox.title")}>
            <Show when={isWindows()} fallback={<p>{museSandboxNote()}</p>}>
                <WindowsNotice />
            </Show>
        </section>
    );
}
