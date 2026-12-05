# Pane resize: audit of what the docs say against what the code and the record show

**Status:** analysis — audit and correction list (Jory@narko, 2026-12-04, task 49226). Rows 1 to 4 are corrected in the PR that carries
this file (`pane-body-hold.ts`); rows 8 to 24 in the doc-corrections PR; each row says what to change. Companion to `SPEC_PANE_RESIZE_LIVE_CONTENT_2026_12_04.md` (the RCA, which this audit came from).
Method: two read-only research passes over `docs/` (window resize; layout, reflow and splitter drag), each statement
below then checked by me in the file named (the "Checked" column says how). Code read at origin/main 28dcc6f; the clone's
git history is grafted, so a PR number is cited from GitHub, not from `git log`.

Legend. **Stale**: said something true once, no longer true. **Wrong**: was never what the code did. **Gap**: nothing
written. **Scope**: true, but reads as if it covered more.

## 1. The hold itself: nothing was written

| # | Where | Finding | Correction |
| --- | --- | --- | --- |
| 1 | `frontend/app/block/pane-body-hold.ts` header | **Gap.** Cites no spec or PR. The reasons (an all-at-once catch-up made 100 ms frames; 80 to 100 ms for a long transcript) are in PR bodies #8386, #8393, #8426 only. | Name `SPEC_PANE_RESIZE_LIVE_CONTENT_2026_12_04` and the 11-28 transcript spec in the header. |
| 2 | same, lines 9 to 12, "Which panes: every pane of the tab whose layout is being dragged" | **Stale.** Only the panes the drag resizes are held (`paneHeldByDrag`, `isSplitterHeld`; PR #8159, #8782). Checked: header read; `layoutResize.ts` held set. | Rewrite the sentence: the panes the drag resizes (all siblings with Shift). |
| 3 | same, lines 97 to 99, "its layout (80 to 100 ms for a long transcript)" | **Unverified figure** in a comment. The 11-28 spec says to decide "not on the 80-100 ms figure in a comment"; #48765 measured 33 to 117 ms. | Replace with the measured range and its source. |
| 4 | `HEAVY_VIEWS = {agent}` (`:30`) with its comment | **Wrong scope.** A cost is attributed to a view kind; the comment says "a transcript". Empty and short agent panes share it. | Changes with S2 of the spec; until then, say so in the comment. |
| 5 | the choice of 500 ms (`DEFAULT_DRAG_REFRESH_MS`) | **Gap.** PR #8386 lists the cost of 500 ms as "Not checked". The 150 and 250 ms lab results of 2026-11-25 (`drag-perf-pace150.json`, `-pace250.json`) were never written down. | Recorded now in the spec, section 2. |
| 6 | Kanban #48711 closing note ("no evidence of lag since 8411") | **Gap in the evidence.** It read a 0.60.47 log with no `[perf] border-*` lines. The line is written once per drag of five moves or more; the operator's 0.60.56 log has `border-content` lines showing content 423 to 455 ms behind. | Add a note to #48711 and #48765 pointing at the spec. |
| 7 | `docs/specs/INDEX.md` | **Gap.** The 2026-12-04 spec is not listed; the index is generated (`scripts/gen-docs-index.mjs`) and its check fails until the row is committed. (A first draft of this row said no row was needed; the CI check showed otherwise.) | Done in the PR that carries the spec: `bash scripts/gen-docs-index.sh`. The audit report is not a spec and has no row. |

## 2. Stale or wrong statements in older docs

| # | Doc, place | Says | Now | Checked | Correction |
| --- | --- | --- | --- | --- | --- |
| 8 | `SPEC_PANE_REFLOW_ANIMATION_2026_05_29.md` lines 47 and 61 | "Keep the debounce only for the resize-drag path"; "content stays debounced/instant as today" | No debounce: the inner rect is applied at once in every case (`layoutModelHooks.ts:172-185`). The hold is what delays a splitter drag's content. | read both | Strike the debounce sentence; point at the hold. |
| 9 | `PANE_LAYOUT_AND_REFLOW_ARCHITECTURE.md` line 97 | Body size comes from `useDebouncedNodeInnerRect` | Also `usePaneBodyHold` (`block.tsx:310`), which holds the body for a splitter drag | read | Add the hold; note the hook no longer debounces. |
| 10 | same, line 100 | Drag path is `updateTree(false)` | The trailing `updateTree(false)` was removed (PR #8686); the reducer's one pass remains | PR text; agent could not find it in code | Reword to one layout pass per move. |
| 11 | same, line 137 | A `prefers-reduced-motion` reset in `app.scss` | Not there (the document's own note says so) | agent | Delete or relocate. |
| 12 | `REPORT_LIVE_REFLOW_REAL_SIZES_2026_11_10.md` line 73 | A splitter drag lays each pane out "at the display's rate with the same panes" | Bodies are held in a splitter drag; they lay out at 80 ms pause or 500 ms | read | Correct the comparison (its point, that a move-drag frame costs one layout, stands). |
| 13 | `REPORT_PANE_SIZE_BADGE_HIDDEN_ON_BROWSER_PANES_RCA_2026_10_12.md` lines 45 to 47 | "during it the page stays live ... keeping it live while it is resized is the point of the perf work" | The page is held to its starting size while it grows and stops 32 px short for the badge (`use-pane-rect-sync.ts`: `createDragHold`, `SIZE_BADGE_STRIP_CSS`) | read | Add a dated note: since #8159 the page catches up on the drag clock. |
| 14 | `SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md` lines 85 and 117 | The showing tab "follows live while the border is dragged"; cites "pane-border-drag" work | Held bodies catch up on the clock; no doc by that name exists. Superseded by `SPEC_PIN_TRANSFORM_FACILITY_2026_12_02`. | read | Point at the spec; or leave, superseded. |
| 15 | `SPEC_WINDOW_RESIZE_NO_PAINT_DELAY_2026_09_24.md` section 2.2 ("grid frozen for the whole drag") | Terminal refit trails a 50 ms debounce | Live refits, at most 2 per frame on a time credit (`term-resize-policy.ts`: `LIVE_REFITS_PER_FRAME = 2` and a time credit); no debounce on the live path | agent, code lines | Mark section 2.2 historical; section 4.1 "every frame, no timer" becomes "up to two per frame". |
| 16 | same, section 4.5 | The rule: no trailing debounce on painting | Scoped to window resize, and not applied to the splitter drag's hold | read | Add: the splitter drag is under the same rule; see the live-content spec. |
| 17 | `ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md` section 4 | Same frozen-grid statement | Same | agent | Mark historical. |
| 18 | same, section 3.6 | "No `WM_SIZE` ... handling" | `crates/cef/src/client/wndproc.rs:263, 551-557, 582` handles `WM_SIZE` for child-window browser panes (`follow_window_size`) | grep | Correct, or scope to the 10-06 build. |
| 19 | `SPEC_RESIZE_DEFAULT_FLIP_AND_WINDOW_EDGE_SHIFT_2026_08_26.md` section 1.2 | "no `WM_SIZING`/`WM_ENTERSIZEMOVE` handlers" | `wndproc.rs:484-539` has `WM_SIZING` handling for Shift window-edge resize; also the body's flip was reversed 2026-10-31 (its header says so) | grep | Mark section 1.2 historical. |
| 20 | `REPORT_INTERACTION_QUIRKS_AUDIT_2026_11_10.md` row 12 and line 141 | A splitter `pointermove` re-lays out the tree: "expected" | Pre-hold measurement (47 calls, 4.9 s, 87/240 ms); #7023 and #8686 changed the path | agent | Add "before #8159". |
| 21 | `SPEC_SHIFT_DRAG_GROUP_RESIZE_2026_08_03.md`, `SPEC_RESIZE_DEFAULT_FLIP...` line references into `layoutResize.ts` | Point at `:56-142`, `:238-341`, `:157-260` | `onResizeMove` is at `:372`; held set `:428`; release `:531-549` | agent | Refresh or drop the line numbers. |
| 22 | `SPEC_PANE_RESIZE_DIMENSION_OVERLAY_2026_05_26.md` section 2.1 | "every other pane ... also shifts" | Only with Shift (`layoutResize.ts:452-485`) | agent | Add "with Shift". |
| 23 | `ANALYSIS_BROWSER_PANE_RESIZE_ARCHITECTURE_2026_10_06.md` | "fast drag" | A window grow, not a splitter drag; its numbers say nothing about splitters | read | Add a scope sentence. |
| 24 | `docs/retro/perf-baseline-2026-05-09.md` lines 89 to 95 | Pane-resize metrics "not driven" | Now measured (E2, E3 of the spec) | agent | Link. |

## 3. What was right

The 2026-09-24 and 2026-10-06 window-resize findings that matter here hold: window resize has no hold (no reference to
`pane-body-hold` in `window-resize.ts`), the 50 ms tile debounce is gone (`layoutModelHooks.ts`), terminal live refits
are budgeted (`term-resize-policy.ts`), and hidden tabs skip layout and catch up one per idle period
(`workspace.tsx`, `pane-leaf-members.tsx`; PR #8180, #8293). These are the reference behaviour for S1 of the spec.

## 4. Open: what the audit could not settle

- PR #1735 (the 50 ms debounce removal) is cited by the docs; the clone has no history before it, so it is read from
  GitHub, not verified in code history.
- Row 10: the removal of the trailing `updateTree(false)` is from PR #8686's text; the code path was not traced to confirm.
- Editor and Shortcuts per-frame layout cost: no doc gives one (the lab's tab included them; they reported no catch-ups in
  the run, so no figure exists).
- Mac and Linux behaviour of the hold: only PR #8159 and #8782's look checks.
