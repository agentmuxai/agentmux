// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * MuseSandboxNotice: on a Muse Code agent's Create step, what Muse's own sandbox needs on this computer and whether it
 * needs administrator rights, said before the agent's shell fails. On Windows it carries the button that runs the
 * one-time setup in a terminal pane (Windows asks for administrator approval there); on Linux and macOS there is
 * nothing AgentMux can run for the person, so it is the sentence alone. A panel in the element, never a modal.
 */

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { isWindows } from "@/util/platformutil";
import { createSignal, Show, type JSX } from "solid-js";
import { museSandboxNote } from "../defaults/muse-sandbox-note";
import { runMuseSandboxSetup } from "../flows/run-muse-sandbox-setup";

export function MuseSandboxNotice(): JSX.Element {
    // The button locks while its pane opens (the kit's Button holds until the promise settles) and stays off once the
    // pane has opened: a second click would start a second setup, and each one raises an administrator prompt.
    const [opened, setOpened] = createSignal(false);
    const setup = async () => {
        if (await runMuseSandboxSetup()) setOpened(true);
    };
    return (
        <section class="agent-create-panel-text" data-testid="muse-sandbox-notice" aria-label={t("museSandbox.title")}>
            <p>{museSandboxNote()}</p>
            <Show when={isWindows()}>
                <Button tone="quiet" icon="shield-halved" disabled={opened()} onClick={setup} data-testid="muse-sandbox-setup">
                    {t("museSandbox.setup")}
                </Button>
            </Show>
        </section>
    );
}
