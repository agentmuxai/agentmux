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
import { Show, type JSX } from "solid-js";
import { museSandboxNote } from "../defaults/muse-sandbox-note";
import { runMuseSandboxSetup } from "../flows/run-muse-sandbox-setup";

export function MuseSandboxNotice(): JSX.Element {
    return (
        <section class="agent-create-panel-text" data-testid="muse-sandbox-notice" aria-label={t("museSandbox.title")}>
            <p>{museSandboxNote()}</p>
            <Show when={isWindows()}>
                <Button tone="quiet" icon="shield-halved" onClick={() => void runMuseSandboxSetup()} data-testid="muse-sandbox-setup">
                    {t("museSandbox.setup")}
                </Button>
            </Show>
        </section>
    );
}
