// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { openWrappers } from "@/app/deeplinks/open";

/** A task as a person names it: its number, on `board` (a slug) or, with none, the default board's. */
interface TaskRef {
    number: number;
    board?: string;
}

/**
 * A person's open of a task: the Kanban (this tab's, or a new one) with its drawer open, through the resolver's typed
 * wrapper (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R11a, R15). Every way in (a link in a message, a held
 * chip, the Atlas) comes through here; the resolver makes it one step of the window's trail, and the task's drawer
 * holds the pane's focus, not the Find box (SPEC_DEEP_LINK_FOCUS step 3). `floating`: a new Kanban in a window of its own.
 * Answers why it was refused, or nothing when it opened.
 */
export async function openKanbanTask(task: TaskRef, how: { floating?: boolean } = {}): Promise<string | undefined> {
    const wrappers = await openWrappers();
    const result = await wrappers.openTask(task, { source: { kind: "person", via: "click" }, ...(how.floating ? { floating: true } : {}) });
    return result?.outcome === "refused" ? result.reason?.text : undefined;
}
