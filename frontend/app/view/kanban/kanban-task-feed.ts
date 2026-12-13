// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The task index for a window with no Kanban open (links spec §4.3): the numbers only, loaded once when a surface
 * first needs them, and again when the queue changes. A Kanban that is open publishes the same data itself.
 */

import { followBoard } from "./kanban-follow";

let following = false;

/** Idempotent: starts the first load and the follow of the queue. The follower publishes each board it reads to the links. */
export function followTasks(): void {
    if (following) return;
    following = true;
    followBoard({
        onBoard: () => {},
        // No task index: a number stays plain text until the next change of the queue.
        onError: (err) => console.warn("[links] couldn't load the tasks", err),
    });
}
