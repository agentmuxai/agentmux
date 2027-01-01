// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { PaneReadiness } from "@/app/store/pane-readiness";
import { createMemo, type Accessor } from "solid-js";
import type { DocumentNode } from "../../agent-model/types";
import { historyStillLoading } from "./components/HistoryLoadingRow";

/** What the pane holds is not yet known: it is still being read, or the read failed and an empty pane proves nothing. */
export const conversationUnknown = (feed: {
    readiness: Pick<PaneReadiness, "phase" | "pendingGates">;
    history: { openFailed: Accessor<boolean> };
}): boolean => feed.readiness.phase() === "assembling" || historyStillLoading(feed.readiness) || feed.history.openFailed();

/** Nothing but the pane's own lines (a sign-in notice) is no conversation. */
export const hasNoConversation = (nodes: ReadonlyArray<DocumentNode>): boolean =>
    nodes.every((n) => n.id.startsWith("system_notification_"));

/**
 * Decided once, when the history has loaded: a pane that opened with no conversation has none to lose, however much
 * is said in it later.
 */
export function createOpenedEmpty(loading: Accessor<boolean>, nodes: Accessor<ReadonlyArray<DocumentNode>>): Accessor<boolean> {
    const opened = createMemo<boolean | undefined>((was) => was ?? (loading() ? undefined : hasNoConversation(nodes())));
    return () => opened() === true;
}
