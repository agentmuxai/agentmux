// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The model the last reply came from, against the one the pane is set to run (the Runtime trigger's chip and panel note). */

import { createMemo } from "solid-js";
import { replyMismatch, sameModel } from "../resolved-model";
import type { RuntimeAgreement } from "../process-runtime";

/**
 * `props.lastReplyModel` is the pane's own reading of its last reply; `sig.observedModel` is what srv says the running
 * process's last reply came from; `shown` is the pane's runtime selection. `unasked` is true when the selection does not
 * say which model the agent was to run: a model route's agent runs the route's model, and an ACP harness picks among its
 * own (`shown` then holds Claude's default, which nothing asked the harness for).
 */
export function createReplyFacts(
    props: { lastReplyModel?: string | null },
    sig: { observedModel: () => string | null; shownAgreement: () => RuntimeAgreement },
    shown: () => { model: string },
    unasked: () => unknown
) {
    const deps = {
        lastReply: () => props.lastReplyModel,
        observed: sig.observedModel,
        selected: () => shown().model,
        unasked: () => !!unasked(),
        agreement: () => sig.shownAgreement().kind,
    };
    // The last reply, once srv confirms the process now running made it: srv drops what it saw from a process that ran
    // another model, so a reply from before a switch is never held against the new selection.
    const replyModel = (): string | null => {
        const [reply, seen] = [deps.lastReply(), deps.observed()];
        return reply && seen && sameModel(reply, seen) ? reply : null;
    };
    // The model that answered, when that reply came from another than the one the pane is set to run.
    const replyMismatchId = createMemo((): string | null =>
        deps.unasked() ? null : replyMismatch({ selected: deps.selected(), lastReply: replyModel(), agreement: deps.agreement() })
    );
    return { replyModel, replyMismatchId };
}
