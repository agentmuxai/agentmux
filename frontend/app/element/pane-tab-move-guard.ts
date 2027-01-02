// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A tab that goes to another pane, or a pane that goes to another window tab, is built again there, which loses what is
 * only in its view. Whoever knows about that registers the question here (editor-unsaved-reveal.ts).
 */

/** Null: nothing of these would be lost, so they move at once. */
type Guard = (blockIds: readonly string[]) => Promise<boolean> | null;

let guard: Guard = () => null;

export function setPaneTabMoveGuard(next: Guard): void {
    guard = next;
}

/** Make `move`, asking first when it would lose something: then the tab goes back meanwhile, and false is returned. */
export function movingTabs<T>(blockIds: readonly string[], move: () => T): T | false {
    const asked = guard(blockIds);
    if (!asked) return move();
    void asked.then((go) => go && move());
    return false;
}

/** The same question for a caller that waits for the answer: true when these may move. */
export async function mayMoveTabs(blockIds: readonly string[]): Promise<boolean> {
    return (await guard(blockIds)) ?? true;
}
