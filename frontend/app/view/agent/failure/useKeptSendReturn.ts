// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A message the pane refused is offered again by the failure row: Retry sends it, Dismiss gives it back. A sign-in made
 * somewhere else takes the row away with neither, so the text goes back to the composer instead of staying unseen. It is
 * not sent by itself: the person may have moved on.
 */

import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { createEffect, createMemo, onCleanup, type Accessor } from "solid-js";
import { refusedSendOf } from "./refused-send";
import { restoreRefusedSend } from "./refused-send-restore";

/** srv raises a refusal's row after the refusal, and a recovery sends the message itself: both are waited for. */
const WAIT_MS = 1_000;

export function useKeptSendReturn(opts: {
    blockId: string;
    canRetry: Accessor<boolean>;
    loginWaiting: Accessor<boolean>;
    paneModel: Pick<AgentPaneModel, "state">;
}): void {
    const unoffered = createMemo(
        () =>
            !!refusedSendOf(opts.blockId) &&
            !opts.paneModel.state.failure &&
            !opts.canRetry() &&
            !opts.loginWaiting() &&
            // A send under way may be Move here's, which reads what is kept to tell whether it went.
            opts.paneModel.state.turnPhase.kind !== "Submitting",
    );
    createEffect(() => {
        if (!unoffered()) return;
        const timer = setTimeout(() => void restoreRefusedSend(opts.blockId), WAIT_MS);
        onCleanup(() => clearTimeout(timer));
    });
}
