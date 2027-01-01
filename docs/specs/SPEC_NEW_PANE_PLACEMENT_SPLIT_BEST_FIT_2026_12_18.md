# Spec: New panes use the best-fit split

**Status:** active — first slice in PR #11984; person-started pane opens now share the helper.
**Date:** 2026-12-18

## Goal

When AgentMux opens a new pane beside an existing agent, it chooses the split
that gives the resulting panes the most usable geometry instead of always
creating a full-width bottom strip. The behavior must remain deterministic and
must preserve an explicitly requested target.

## Behaviour

### Default anchor

For the first implementation slice, this rule applies to the **New Agent**
command and its ordinary keyboard/command-palette entry points. Other open
flows (widgets, browser panes, shortcuts, drag/drop and agent deeplinks) retain
their existing placement rules until a later spec extends the contract.

The current agent or pane is the anchor. If there is no current agent, or the
anchor is no longer present in the active tab, the command uses the existing
default-pane placement rather than creating a block and leaving it unplaced.
An agent in another tab is not silently moved; the command falls back to the
active tab's current pane.

### Best-fit split

The placement helper evaluates the legal split directions for the anchor's
rectangle. It prefers the direction that:

1. keeps both resulting rectangles above the minimum usable width and height;
2. minimizes the worse resulting aspect-ratio distortion; and
3. preserves the largest usable area for each resulting pane.

Ties are resolved with the stable direction order chosen by the layout
implementation. The result is a normal layout split, not an overlay, shelf, or
full-window bottom strip. The new pane receives focus, matching ordinary
explicit pane creation.

If no candidate satisfies the minimum geometry, the helper chooses the legal
candidate with the least distortion and still creates the pane. It never
silently refuses a valid New Agent request solely because the window is small.

### Explicit requests and failure

An explicit target or split direction remains authoritative. Best-fit selection
is used only when the caller asks for the default “beside” placement.

### Person-started pane opens

The same default placement applies to the person-started paths that create a
new pane without an explicit target: the widget bar, the empty-tab pane menu,
palette open commands, and Ctrl+N. Singleton views still focus their existing
pane unless the person explicitly asks for a new one; magnified widget entries
keep their full-size placement. These paths preserve the same floating,
minimized, maximized, overlay, missing-focus, and small-window fallbacks as
New Agent. Pane tabs, browser links, sign-in flows, agent self-opens,
drag/drop, and close behavior remain outside this slice.

Target validation happens before block creation. A stale or invalid target
leaves the layout and block store unchanged and reports the standard placement
error. A missing anchor uses the documented fallback; it is not treated as a
stale explicit target.

Closing or dragging panes is out of scope. This spec does not change focus or
space-reclamation rules for those operations.

### Other layouts

These cases are part of the acceptance discussion, but only the New Agent
default path is implemented in the first slice:

| Situation                      | Required result                                                                   |
| ------------------------------ | --------------------------------------------------------------------------------- |
| One pane                       | Split the pane in the direction that leaves two usable rectangles.                |
| Two side-by-side panes         | Prefer splitting the focused/anchor pane, not the root into a bottom strip.       |
| 2x2 grid                       | Split the anchor or best-fit candidate, preserving the grid's useful proportions. |
| Many columns                   | Split a suitable column pane rather than adding a very wide short strip.          |
| Tall or wide window            | Choose the orientation that avoids a sliver in that window shape.                 |
| Maximized pane                 | Keep existing maximized-pane behavior; do not silently split it.                  |
| Agent opens beside itself      | Preserve the agent deeplink's explicit reuse, focus, and cap rules.               |
| Browser opens beside its agent | Preserve the browser flow's current target and focus contract.                    |
| Drag/drop                      | Preserve existing drop zones and explicit target semantics.                       |
| Closing a pane                 | Preserve existing close and space-reclamation behavior.                           |

The build must not broaden the first slice to these flows without a follow-up
decision and tests for their separate contracts.

## Build guarantees

- New Agent opens beside the current pane using a deterministic best-fit split.
- Explicit targets and directions continue to work unchanged.
- Invalid explicit targets fail before creating a block.
- The implementation does not change widget singleton reuse, browser placement,
  deeplink caps, drag/drop behavior, or close behavior.
- Tests cover wide, tall, and small anchor rectangles, ties, stale targets,
  absent anchors, explicit directions, and focus.
- The spec/build review includes before/after layout captures from an isolated
  task-dev build; the operator's running AgentMux is never used.

## Decisions for operator approval

1. **Scope:** Approve the first slice as New Agent only.
   **Recommendation:** Approve; extending every open path at once would mix
   unrelated placement contracts.
2. **Minimum geometry:** Use the existing layout minimums rather than a new
   per-feature threshold.
   **Recommendation:** Approve; this keeps the helper consistent with layout
   validation.
3. **Tie order:** Keep a stable implementation-defined order.
   **Recommendation:** Approve; callers should not depend on a visual tie.
4. **Small-window fallback:** Create using the least-distorting legal split.
   **Recommendation:** Approve; avoid surprising refusal of a valid command.

## Files read

- `frontend/app/store/block-layout-actions.ts`
- `frontend/app/window/action-widgets-config.ts`
- `frontend/app/store/command-registry.ts`
- `frontend/app/store/keymodel-blockcreate.ts`
- `frontend/app/deeplinks/open.ts`
- `frontend/app/block/pane-actions.ts`
- `frontend/app/store/block-layout-actions.split.test.ts`
- `frontend/layout/lib/layoutNode.ts`
- `crates/srv-core/src/backend/layout/intent.rs`
