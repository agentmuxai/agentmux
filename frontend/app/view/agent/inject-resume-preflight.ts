// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Pane-open continuity notice injection for the LIVE working document — a
 * render-time synthetic (never persisted, never dispatched into the reducer
 * store), the same shape as `inject-history-link.ts`.
 *
 * Answers, at the top of the transcript, the question the pane could never
 * answer before the user typed: is the conversation below actually going to be
 * continued? See `hooks/useResumePreflight.ts`.
 */

import type { DocumentNode, ResumePreflightNode } from "../../agent-model/types";
import type { SessionResumePreflightResult } from "@/app/store/rpc-api";
import { hasNoConversation } from "./conversation-at-open";

/**
 * The notice node, or `null`: nothing is lost, there is no conversation to lose (only the pane's own notices), or a
 * real `session_outcome` row has already said what happened.
 */
export function buildResumePreflightNode(
    nodes: ReadonlyArray<DocumentNode>,
    preflight: SessionResumePreflightResult | null,
    pending: boolean,
): ResumePreflightNode | null {
    // Runs on every stream flush, so the verdict rules most panes out before the list is walked.
    const verdict =
        preflight?.verdict === "fresh" || preflight?.verdict === "recover"
            ? preflight.verdict
            : null;
    if (!pending && verdict == null) return null;
    if (hasNoConversation(nodes)) return null;
    if (nodes.some((n) => n.type === "session_outcome")) return null;

    if (pending) {
        return { type: "resume_preflight", id: "resume-preflight", pending: true, steps: [] };
    }
    if (!preflight || verdict == null) return null;

    return {
        type: "resume_preflight",
        id: "resume-preflight",
        verdict,
        recoverableSessionId: preflight.recoverable_session_id,
        pending: false,
        steps: preflight.steps ?? [],
    };
}

/**
 * Prepend the notice to the document. Front of the list on purpose: it's about
 * everything below it, and `injectHistoryLink` runs after this so the history
 * link keeps its own position relative to a `session_outcome` boundary.
 * Returns `nodes` unchanged when there's nothing to say.
 */
export function injectResumePreflight(
    nodes: ReadonlyArray<DocumentNode>,
    node: ResumePreflightNode | null,
): DocumentNode[] {
    if (!node) return nodes as DocumentNode[];
    return [node, ...nodes];
}
