// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Which tracked blocks are a Fleet row. */

/**
 * Whether a blockId in `buildTree()`'s row list should render a row: false only when its MOS oref
 * has definitively resolved to nothing. While loading it returns `true` (render, as before;
 * self-corrects when the fetch resolves) because `MOS.getMuxObjectAtom` seeds a fresh oref with `{
 * value: null, loading: true }` (`mos.ts`'s `createMuxValueObject`), so a just-spawned real block
 * would otherwise look like a phantom on the first `buildTree()` pass (#2438; plausibly the cause
 * of "a live-spawned subagent wasn't observed in Swarm").
 *
 * A `null` block with `isLoading === false` means the fetch completed with nothing there: usually a
 * subagent's `parent_block_id` (added to the row-id set as a registration-ordering fallback) that
 * never resolved to a registered block, or a pruned block whose subagent record outlived it
 * (`prune_block` runs on BlockDeleted/TabDeleted/WorkspaceDeleted; a block whose own registration
 * never completed was never "deleted"). A placeholder `"Agent"` row for such an id is
 * indistinguishable from a real agent and leaves any grouped dispatch as an empty "No activity yet"
 * row. Distinct from a real block whose `agentName` hasn't reached its meta yet (`buildTree()`'s
 * `"Agent"` fallback). Pure, so it is unit-testable without MOS
 * (RETRO_SWARM_PHANTOM_ROWS_AND_STALE_TRACKING_2026_08_06.md).
 */
export function hasRenderableBlock<T>(block: T | null | undefined, isLoading: boolean): boolean {
    if (isLoading) return true;
    return block != null;
}

/**
 * An agent pane with no agent in it, such as one taken back to My Agents: srv still tracks its stopped controller,
 * but it is not a row. Only agent panes: a terminal running an agent's CLI has neither key and is one.
 */
export function holdsNoAgent(meta: Record<string, unknown> | undefined): boolean {
    return meta?.["view"] === "agent" && !meta["agentId"] && !meta["agentName"];
}
