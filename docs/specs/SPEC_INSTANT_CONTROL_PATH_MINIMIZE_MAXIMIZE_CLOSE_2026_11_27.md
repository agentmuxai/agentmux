# Minimize, maximize and close: one control path that paints first, with guards

**Status:** active. Approved; written for task #48769; built as #48770 in three steps (§5): step 1, the click-to-paint line, is merged (PR 8469); step 2, `runControl` and its guards for the three pane controls, is merged (PR 8755, §5.1); step 3, the retire queue for a closed pane's view, is described in §5.2. Step 5, Restore from a maximized pane, is in §5.4 and its PR.
**Author:** Loap-3@narko (2026-11-27).
**Scope:** `frontend/layout/lib/layoutNodeModels.ts` (the three header handlers), `layoutMinimize.ts`, `layoutMinimizeMergeApply.ts`, `layoutMagnify.ts` (`closeNode`), `layoutGeometry.ts` (`updateTree`), `frontend/app/tab/tabcontent.tsx` (`beforeNodeDelete`), `frontend/app/window/window-close.ts`, `frontend/app/block/blockframe.tsx`, the view registry's pane-type teardown, and a new module for the control path. Nothing here is built yet.

Words: a **control** is the header's Minimize, Maximize or Close, or the window's own three buttons. **Paint** is the first frame in which the person can see the result. **Before-paint work** is anything that runs in the click's task or in the frame the click lands in; **after-paint work** is queued to run after that frame.

## 0. The ask, and what this spec found

The ask: when a control is clicked there is a delay before the UI answers; check that nothing sits in between, keep that path as clear as possible so the reaction is instant, and consider one API with guards, since it also applies to maximize and close and may differ by pane type. It is the fourth gesture in a week with the same complaint (drag, minimize in #48231, tear-off in #48664/#48665, now this), and each fix was one handler.

What the code and the logs say, in one paragraph. The three pane controls are already close to the shape asked for: they run **no awaited call before the visual state changes**, except a pane's Close when it has an agent that is not parked or a browser (§1). What stands between the click and the paint is (a) work in the click's own task, mostly layout reads and the pane's unmount, (b) work started by the press before the click (the drag picture, fixed in two PRs, §4), and (c) a page that is already busy (a streaming pane), which the click can't fix and the path can only avoid adding to. The window's own Close awaits a srv call before it asks the host to close. The app has no per-click timing for a control, so today nobody can say from an installed build which of these a slow click was.

## 1. The path today, per control

Marks: **R** read in the code (file and line from this branch, which is origin/main `7e13363cb4`); **M** measured and recorded; **I** inferred, not measured; **N** not looked at.

### 1.1 Pane Minimize (plain click) — R, no timing for it

| # | Step | Runs | Before paint? |
|---|---|---|---|
| 1 | Press on the header: starts the drag picture (`toPng`, 100 to 260 ms of main thread) unless the press is on a control (#8289, on main) | page | before the click; fixed for every control |
| 2 | A pointer resting 250 ms on a control starts the same picture | page | #8423 guarded it and was **closed**: its A/B showed no gain beyond the spread between two baseline rounds (§1.6). The picture still shows in the idle profiles below |
| 3 | `toggleMinimize` → `minimizeNodeToggle` (`layoutMinimize.ts:101-136`), `countExpandedLeaves` tree walk | page | yes, cheap (I) |
| 4 | Merge path (the default when a neighbour is open): `pillRects` (`layoutMinimizeMergeApply.ts:37,77-86`) is one `getBoundingClientRect` per tab pill, **before any write** | page | yes, a layout read; it forces style and layout only if the page is dirty (I) |
| 5 | `moveBlocksInStack` (`layoutStack.ts:467`): model writes, `updateTree`, `focusNode`, then a fire-and-forget `pane.moveTabs` RPC | page, srv | writes yes; RPC does not wait |
| 6 | `updateTree` (`layoutModel.ts:723`, `layoutGeometry.ts:197-283`): the container rect is read with `getBoundingClientRect` at `layoutGeometry.ts:842` **unless** an observed, held or splitter rect is present (`layoutModel.ts:782-790`) | page | yes; a forced layout when no cached rect exists (I) |
| 7 | `settleTreeChange` / `openSettlingPass`: sets the glide signal synchronously; the glide waits at least 2 frames, up to 400 ms when frames run late (`settlingPass.ts:301,317-356`) | page | the glide is the visible part; its start is not blocked |
| 8 | `commitTreeState` then `flushLayoutOutbox` → `LayoutApplyIntentCommand` (awaited **inside the background flush**, 3 attempts) | page → srv | after paint |
| 9 | Chip case (Shift) skips 4 and 5 and uses `commitToggle` → `treeReducer` → 6 to 8 | page | same as above |

Pane-type work in Minimize: none found in the layout code. The browser pane's native page follows the pane through `use-pane-rect-sync.ts` (a rAF sample while the pane reflows, `:185-190`); whether that costs anything on minimize was **not traced** (N).

### 1.2 Pane Maximize — R

`toggleMagnify` → `magnifyNodeToggle` (`layoutMagnify.ts:32-43`) → `treeReducer` sets `magnifiedNodeId` and `focusedNodeId` → `updateTree` with the same container-rect read (step 6) → no glide (`settlingPass.ts:194-197`) → `useMagnifiedLeafMount` moves the leaf with `appendChild`, so the view is not disposed (`TileLayout.core.tsx:525-548`) → `focusManager.requestNodeFocus` (`layoutModel.ts:740-742`, retries up to 60 frames) → outbox as above. No awaited call before the visual change. Pane-type work: none found (N for the browser's rect sync).

### 1.3 Pane Close — R

1. The header says "Closing" before the first await, and the body goes inert (`layoutClosing.ts:39-42`, `PaneChrome.tsx:220-223,251`). This is the visible half of the shape asked for, and it exists since SPEC_PANE_CLOSING_INDICATOR_AND_FASTER_CLOSE_2026_10_28.md.
2. `beforeNodeDelete` (`tabcontent.tsx:141-180`) awaits, in order: the busy probe for agent members that are **not parked** (two awaited RPCs per agent, `:60-62`; parked agents, the default, skip it); the in-pane confirm if busy; `leavePrompts` for **browser** members, an awaited host call raced against a **1000 ms** budget (`leave-prompt.ts:34-47`); that confirm if any. A pane with neither (terminal, editor, files, settings, widget and the rest) passes through in microtasks.
3. A non-parked agent closes **in place** under its shutdown log (`close-with-log.ts`): the pane stays until srv removes it. By design (N for how long it takes).
4. `treeReducer(DeleteNode)` → `updateTree` (`validateFocusedNode`, `cleanupNodeModels`, `settleTreeChange`) → `commitTreeState`: the pane's view **unmounts in the same task** (`block.tsx:533-553` `onCleanup`, `disposeViewModel`). So the view-type teardown below runs before the next paint (I: Solid unmounts synchronously on the commit; not verified against the Solid version).
5. `await onNodeDelete` → `ObjectService.ClosePane` (the srv saga: park or tear down agents, delete blocks, delete the layout node; up to `SHUTDOWN_GRACE` 5 s for a non-parked block). Background. On error: a flash message and a rethrow (`tabcontent.tsx:119-125`).

### 1.4 By pane type (only what differs) — R

| Pane type | Close: extra work | Where it runs vs the paint | Min / Max |
|---|---|---|---|
| agent | busy probe and confirm only if not parked; non-parked wind down in place; srv parks or tears down | probe before; srv after | none found |
| terminal | `termwrap` dispose: flush size, `terminal.dispose()`, release the WebGL context, unregister agent (`termwrap.ts:533-580`) | unmount, **before paint** (I) | none found |
| browser | leave-prompt host call (up to 1000 ms) **before**; then native page close IPC `browser_pane_close`, host `Closing` lifecycle | before and after | rect sync not traced (N) |
| editor / viewer | `editor-model.ts:1468-1479`: `_docTabsSaver.flush()` (what it does not traced, N), CodeMirror teardown; **no dirty-file check found in the close path** | unmount, before paint (I) | none found |
| sandboxed widget | `WidgetsEndSessionCommand` fire-and-forget, iframe removed, port closed 1000 ms later | mostly after | none found |
| settings, files, sysinfo, swarm, kanban and the other views | only generic unmount | before paint | none found |

So the pane types differ in Close, and in nothing else on this path that the code shows. What differs the most is not the type but **what else the page is doing**: a window of streaming agents or terminals keeps the main thread busy, and then any click waits (below).

### 1.5 The window's own controls — R

- Minimize and Maximize: `getApi().minimizeWindow()` / `maximizeWindow()` POST to the host, **not awaited** (`cef-api.ts:321-328`). Host: `ShowWindow(SW_MINIMIZE)` or `toggle_maximize_hwnd` inside the handler (`chrome.rs:9-46`). No srv call.
- Close: `requestCloseWindow` (`window-close.ts:123-143`) **awaits** `WindowService.WindowAgents` (a srv call) whenever the window id is known, even if the settings would never warn; then `await closeWindow()` (a host call that runs `close_ask::approve`, `report_window_closed`, then posts the close). If a warning applies, a **window modal** opens (`WindowCloseConfirm`); it is the one the window-modal rule keeps for a whole window.

### 1.6 What the logs and records say

- M, from the #48231 notes (macOS, a lab run, header Minimize): 313 to 461 ms from press to the pane's change with the press picture off; 350 to 460 ms with it on; **1.1 s with agents streaming**. The streaming case is the page being busy, and the path can't remove it.
- M, the app's own `[perf]` lines from an installed build over one day: the `slow-interaction` lines were key and pointer events and **none was a `click` event**. The one line that names a window control was a Minimize press with most of its time as **input delay** (the page was busy), and its host call took a few ms while the answer waited for the page. No slow-close line. I did **not** attribute the other pointerdown lines to pane controls (their target label does not say), and I did not check which release carries #8289, so I do not claim the 43 to 112 ms `presentation` times on button presses are the press picture.
- M, the tear-off latency audit (`docs/reports/REPORT_TEAR_OFF_LATENCY_AUDIT_2026_11_24.md`, §3): a budget of something visible within 100 ms of a gesture, no blocked frame over 50 ms, no forced-layout frame over 16 ms, and the app's own `[perf] long-frame`, `[perf] ipc` and `[perf] long-task` lines as the instrument. It also lists, as the same family of cost, a WebSocket message handler taking 36 to 100 ms with forced layout in over 400 long frames in one day (my #48684 work, now probed by `debug:layoutreadprobe`) and document `click` and `focusin` listeners of 16 to 54 ms. Those are in the page's busy time that any click can land in.
- M, the click lab (`scripts/perf/minimize-click-lab.mjs`) on current main (carries #8289), 2026-11-28, a development build, 12 agent panes streaming, a real click by an input event after a short rest, **no patch, one pass**. Per click: `processing` is the click handler, `presentation` is from the handler's end to the next paint, `clickMs` is the two plus input delay (the browser's Event Timing), `changedAfter` is the first frame in which the pane's height had changed or it was gone, from the press. All ms; each run shown.

  | Control | State | Runs | clickMs | processing | presentation | changedAfter |
  |---|---|---|---|---|---|---|
  | Minimize, plain click | idle | 2 | 448, 544 | 234, 255 | 149, 240 | 127, 387 |
  | Minimize, plain click | busy (4 streaming) | 1 valid of 2 | 424 | 203 | 184 | 297 |
  | Maximize | idle | 4 | 648, 392, 416, 368 | 177, 125, 120, 111 | 423, 261, 270, 233 | 132, 14, 18, 21 |
  | Maximize | busy | 4 | 416, 360, 416, 424 | 136, 114, 128, 165 | 243, 222, 263, 251 | 124, 17, 21, 13 |
  | Close | idle | 2 | 376, 280 | 83, 68 | 247, 175 | 379, 323 |
  | Close | busy | 2 | 488, 384 | 129, 64 | 320, 282 | 405, 369 |

  The second busy Minimize run is not a measurement (handler 1 ms, nothing changed), so it is left out. What the numbers say, and no more: (1) with 12 panes **every control took 280 to 650 ms from click to paint, whether the page was idle or had 4 panes streaming**; the 1.1 s of the macOS streaming run was not reproduced here. (2) **Most of the time is after the handler** for Maximize and Close: presentation was 175 to 423 ms against a handler of 64 to 177 ms. (3) For Maximize the pane's height had changed in the first frame sampled (13 to 132 ms) while the click's paint came 360 to 650 ms after the press: the layout was done early and the frame that shows it was slow. I do not know which of the two the person perceives. (4) The profile's top self time (3 s after the click, so it includes work that follows) is native layout reads (`getBoundingClientRect`, `getPropertyValue`, `querySelector`), `focusComposer`, `onResize` (one-way-flow), `restoreOnce` (keep-on-screen), `dispatchScrollMargin` and `observedGeometry` (the document list), garbage collection and Solid's `runTop`; and, in the idle Minimize and Close runs, the drag picture's `toDataURL`, `setProperty` and `isInstanceOfElement` (71 to 141 ms), so a resting pointer still starts the picture on main. **Not shown:** the profile lists self time only, so the reads are not attributed to a caller: it does not show that `pillRects`, `moveBlocksInStack` or `updateTree` are or are not the source, and it does not separate the click's own work from the work the page does anyway. Limits: 2 to 4 runs per case, one build, no repeat round, so no spread for this run (the two Maximize idle runs of 648 and 368 ms show how wide it can be). An earlier A/B of the resting-pointer guard on the same setup (#8423, closed) had 1 to 4 runs per case and a click-time spread between its two baseline rounds as large as any gap.
- M, the same lab with the profile reduced by caller (`callersOf`), a second pass on the same main, build and machine, 14 panes, 3 to 4 runs per case. **The same build ran about twice as fast as the pass above** (Maximize idle 192 to 264 ms against 368 to 648), so machine load moves absolute times by 2x between passes: compare the shares within a pass, not the milliseconds across passes. Click to paint, ms, each run: Minimize idle 336, 384, 352 and busy 256, 280, 280; Maximize idle 264, 208, 192, 200 and busy 192, 152, 232, 176; Close idle 296, 240, 224 and busy 328, 144, 184. The numbers below are the mean per run over the profile's **first second**, which starts before the pointer moves, so it includes the 270 ms rest before the press. *Inclusive* means the function was anywhere on the stack. The profile's line numbers are those of the dev build's transformed files, not the source's, so files and function names are given and lines are not.

  | Control | Top inclusive callers of the click (ms) | Layout reads, by the script function that asked (ms) |
  |---|---|---|
  | Minimize, plain, idle | the drag picture (`html-to-image` `decorate`, `cloneCSSStyle`) 87; the handler (`minimizeNodeToggle` → `mergeIntoNeighbour`) 28; Solid `completeUpdates` 34 | `getPropertyValue` from `html-to-image` 30; `focus` from `focusComposer` 4; `getBoundingRect` (`layoutGeometry.ts`) 2 |
  | Minimize, plain, busy | the handler 126, of which `moveBlocksInStack` 125; Solid `completeUpdates` 103 | `getBoundingClientRect` from an anonymous function in `block.tsx` 42; from `motion/primitives.ts` 6; `html-to-image` 14; `focusComposer` 5 |
  | Maximize, idle | the handler (`toggleMagnify` → `magnifyNodeToggle` → `treeReducer`) 56; Solid `writeSignal`, `completeUpdates` 82 to 86 | `getPropertyValue` from `html-to-image` 11; `focusComposer` 3 |
  | Maximize, busy | the handler 96, of which `giveBlockFocus` → `focusComposer` 67; Solid `completeUpdates` 73 | all reads 6 or less |
  | Close, idle | `closeNodeOnce` → `treeReducer` → `updateTree` 58 to 59; Solid `completeUpdates` 96 | `getBoundingClientRect` from `getBoundingRect` (`layoutGeometry.ts`) 32; from `rectFromElement` (`pane-overlay.ts`) 22; `focusComposer` 7 |
  | Close, busy | the drag picture 83; `closeNodeOnce` 33, of which `updateTree` 31; Solid `completeUpdates` 47 | `getPropertyValue` from `html-to-image` 25; `getBoundingRect` (`layoutGeometry.ts`) 19; `fadeOutCopy` (`exit-copy.ts`) 16 |

  What it shows: (1) **Close's reads are the cost**: the two functions that read layout during a close, `getBoundingRect` and `rectFromElement`, account for 54 ms of the first second in an idle window, against 58 ms for `updateTree` as a whole. (2) **Maximize has no layout-read cost to remove**; its time is Solid's update (`writeSignal` → `completeUpdates`) and, in a busy window, `focusComposer` (67 of the handler's 96 ms). (3) **Plain Minimize, busy**: `moveBlocksInStack` is 125 of the handler's 126 ms, and the largest layout read is the anonymous one in `block.tsx` (42 ms); `pillRects` does not appear among the reads, so the step-4 read in §1.1 is not what the profile shows. (4) The drag picture shows in the profile for Minimize idle (87 ms) and Close busy (83 ms), but the first second includes the rest before the press, so some or all of it can run **before** the click and not delay it; the lab cannot separate the two, which fits the closed #8423's A/B showing no gain. **Not shown:** whether a read inside `block.tsx`, `rectFromElement` or `getBoundingRect` runs in the click's task or in a later effect (the profile gives the nearest caller, not the whole path to the click); and 3 to 4 runs per case on one host and one build. Limits as above.
- N: no timing of a pane Close, Minimize or Maximize click on an installed (release) build, on macOS or Linux, or on a window with more than 14 panes. §3(c) is how the installed build says it.

## 2. The shape: one control path

Every control goes through one function, in one module (`frontend/layout/lib/controlPath.ts`).

```
runControl({ action: "minimize" | "maximize" | "close" | "window-minimize" | ..., nodeId, paneKind,
             apply: () => void,                 // before paint: sets the visible state, nothing else
             after: AfterStep[] })              // after paint: everything else, in order
```

1. **Before paint: `apply` only.** It writes the visible state in the same task as the click (the layout tree and the signals the header and tile read: minimized, magnified, closing and the pane leaving, the window's own state) and **reads nothing from the DOM and awaits nothing**. The click's timestamp is taken first.
2. **After paint: a queue.** `after` runs after the frame in which `apply`'s result was drawn (a `requestAnimationFrame` then a task, so the browser has painted), one step at a time, in order, each in its own task so a long one can't hold two frames. The steps: the intent outbox flush, `pane.moveTabs`, the focus move, the pane-type work in §1.4, the `ClosePane` call, a browser's native close.
3. **A pane type adds work only by registering an after step.** The registry gains `onControl(action, blockId): AfterStep | void`. There is no before-paint hook; a pane type has no way to add to `apply`.
4. **A second click meanwhile.** Minimize and Maximize each apply their own state at once (the reducer is sequential), and their after steps are **coalesced per node**: the latest state wins, so a double click persists one layout. Close is ignored a second time, as `closingNodes` does today.
5. **A step that fails.** For Close, the pane has already left the screen. A failed `ClosePane` (or a failed native close) is **not a ghost**: srv still holds the block, so the existing `reconcileWithStoredLayout` brings the pane back, and a flash names it ("Couldn't close <title>: <reason>", the existing `pushFlashError`). For layout persistence, the outbox retries as today. A failed pane-type step is logged with its pane kind and never blocks the later steps.
6. **What stays before the paint on purpose.** Anything that can refuse the action: the busy-agent confirm and the browser leave-prompt. They are not slow work; they are a person's question. They run **before `apply`** only for panes that have an agent or a browser, they show the closing state meanwhile (as today), and §6 D3 asks whether the browser's 1000 ms wait should change.
7. **The unmount.** Closing a pane today unmounts its view in the same task. The proposal keeps the pane's tile out of the layout and its DOM hidden in `apply`, and moves the heavy disposal (the terminal's WebGL release, CodeMirror, the browser's native page) to a **retire queue** that runs after the paint, one view per task. This is the largest change and the riskiest one (§5): a view that is gone from the screen but not yet disposed must not take input or write state.
8. **The window's Close** takes the same shape: the dim-and-leave shows at once, the srv agents check and the host close are after steps, and the settings are read first so the srv call is made only when a warning could apply (§4, item 5).

## 3. The guards, in three layers

**(a) Structure.** `runControl` has no before-paint extension point, and the handlers live in a folder that only the control path owns (`frontend/layout/lib/controls/`). A pane type can only call `after`. A new control that does not use `runControl` has no timing line (c) and is found by the check in (b).

**(b) Tests.**
1. A vitest for `runControl`: a handler whose after step is a deliberate 200 ms busy loop, with a fake frame clock; the test asserts the paint callback ran **before** the step started and that the step did not run in the click's task.
2. The same test counts calls to `getBoundingClientRect`, `getComputedStyle`, `offsetWidth` and `scrollHeight` on a stubbed DOM during `apply`, and fails on any; and fails if `apply` returns a promise.
3. A static check, `scripts/check-control-path.mjs`, over the files in `frontend/layout/lib/controls/`: it fails on `await`, `RpcApi.`, `invokeCommand`, `getBoundingClientRect`, `getComputedStyle`, `toPng` or `fireAndForget` outside a function passed as an after step. Cheap (a token scan of a few small files), and it keeps the rule where the files are, so it needs no allow list. It is a ratchet for the three controls and the window's; other gesture paths join it as they move (§5).

**(c) Runtime.** One line per click, so an installed build answers for itself:

`[perf] control click-to-paint action=minimize pane-kind=terminal ms=38 long-frame-in-window=0`

`ms` is from the click's `event.timeStamp` to the frame after the one that applied the state (a rAF pair). The line is `console.info` at or under the budget and `console.warn` over it, and the warn line names the **slowest step and whether it was before paint**. A ring `__controlTrace()` keeps the last 50 (like `__closeTrace()` and `__buttonTrace()`, which stay). Budget, my starting point, not the operator's: visible within **100 ms**, no frame over **50 ms** in the 300 ms after (Camper's audit numbers). The existing `layout-read-probe` is extended to name a forced layout read made during `apply`, by function, so a regression says where.

## 4. Where the present code breaks the shape, and the small fix for each

1. **A press or a resting pointer on a header control makes the drag picture** (100 to 260 ms of main thread). Press: fixed for every control by #8289 (merged; `pressCanStartPaneDrag` and `pressOnControl`, which cover any `button`, link, field, `role=button` and `data-no-drag`). Resting: #8423 guarded it and was closed after an A/B with no gain beyond the baseline spread (§1.6); the picture still appears in the idle profiles, so this item stays open as a candidate, not as a fix with a measured gain.
2. **Minimize's `pillRects` reads layout before the write** (`layoutMinimizeMergeApply.ts:37`). Needed for the flight animation. Small fix: take the rects from the last painted frame's cache (the pills' rects are read on hover or at the previous frame), or read them in the `apply`'s rAF, not in the click task. **Measured (§1.6): `pillRects` does not appear among the layout reads in the profile**, so this fix is not supported by a measurement; do it only if a caller-attributed run on the built change shows it.
3. **`updateTree` reads the container rect when no observed rect exists** (`layoutGeometry.ts:842`). Small fix: make the observed rect always present for the window's layout (a `ResizeObserver` value), so the click path has no read to force. Measured (§1.6): the read from `getBoundingRect` in `layoutGeometry.ts` is 32 ms of the first second of an idle Close (2 to 19 ms elsewhere), so it matters for Close; verify which windows lack the observed rect before changing it.
4. **Close unmounts the view in the click's task** (terminal WebGL release, CodeMirror, widget iframe). Fix: the retire queue (§2.7). Largest item; it can ship after the rest.
5. **The window's Close awaits a srv call it may not need** (`window-close.ts:125`). Small fix: read the settings first and ask srv for the agents only if `warnsBeforeClosing` could return true for these settings; show the dim-and-leave at once.
6. **A browser pane's Close waits up to 1000 ms for the page's answer before the pane leaves** (`leave-prompt.ts:34`). The pane already shows "Closing". Operator's choice (D3).
7. **No per-click timing for any control.** §3(c). This is the first thing to build, and it can ship alone.

## 5. Cost, risk, and what comes next

- **Size.** `controlPath.ts` about 150 lines, the three handlers and the window's three moved into `controls/`, a retire queue about 80 lines, the check script about 60, the tests about 150. No change to srv. The per-pane-type registry entry is optional per view.
- **Risk.** Order of the focus move, the outbox and the intent against a second click; a closing pane that is hidden but not yet disposed (input, store writes); a failed close after the pane left (the reconcile path must be proven with a test, not assumed); the glide's own timing, which `apply` must not change. Each is a test in the build. A build in three steps lowers it: (1) instrumentation only (§3(c) and the probe), measure on the installed build; (2) `apply` and `after` for the three controls, with the guards; (3) the retire queue and the pane-type steps.
- **Next gestures for the same pattern**, in order of how often the operator meets them: pane-tab close (`closeBlockInStack`), switching a pane tab, the tear-off start (`beforeNodeDelete`-like waits do not apply, but the capture does, #48664/#48665), the drop, the wheel zoom (the page's `onwheel` forced layout in the audit's list). A gesture joins by moving its handler into `controls/`, and the check then covers it.

### 5.1 What step 2 built, and what it did not

Built, with tests: `controls/controlPath.ts` (`runControl`, `afterControlPaint`, `deferToAfterPaint`, `controlPaintPassed`) and `controls/paneControls.ts` (the header's Minimize, Maximize and Close). While a control's `apply` runs, the layout's flush to srv and its caret move are held and run after the frame that draws the result, one step to a task, in the order asked; the same step asked for twice before it runs runs once, with the later function. A Close takes the pane out of the layout in the click and asks srv (`ClosePane`) after that frame and after the layout's own send. A step that throws is logged by name and does not stop the steps behind it. `scripts/check-instant-path.mjs` reads `controls/` for an await, a srv or host call, a layout read, a fire-and-forget call or a picture capture outside an `afterControlPaint(...)` call, and `frontend/layout/tests/paneControls.test.ts` counts the layout reads of each control's click (none).

Not built in this step, as listed above: the retire queue (a closing pane's view still unmounts in the click's task, step 3); the pane-type registry entry (`onControl`); the window's own Close (§4 item 5); and a rollback of a close that srv refuses (D4: today a refused close shows the flash and leaves the pane out of the layout). Minimize's merge path still builds its `pane.moveTabs` call in the click, but its send waits for the frame.

### 5.2 What step 3 built, and what it did not

A pane's view model is disposed through `afterControlPaint` (`block.tsx`'s unmount cleanup), so when a control's Close takes the pane out of the layout, the view's teardown (`vm.dispose`: a terminal's GPU context, an editor's document, a widget's frame) runs after the frame that shows the pane gone, one view to a task, and in the click's own task when no control is applying. The pane's registration (`unregisterBlockComponentModel`, the active view model) is still cleared in the click, so nothing finds the retiring view model in the meantime. A test mounts a real `Block`, unmounts it inside a control and checks the dispose waits for the frame.

Not moved: the cleanups a view's own components register with Solid (they still run in the click's task), and a closing pane's subscriptions, which can still write for the one frame before its dispose.

### 5.4 What step 5 built: Restore from a maximized pane (task #49787)

**Requirement:** restoring a pane that was maximized must show the tab's layout in the click's frame, with no delay after
the click. **Found, from the code and a recorded restore:** the restore's handler is not the cost. One measured restore
was 303 ms click-to-paint with a 5 ms handler (another, a maximized vault, 182 ms with 32 ms) — the frame after the
handler. That frame took 301 ms, 128 ms of it style and layout, and nine `ResizeObserver`-driven `scroll-follow` size
changes ran just before it.

The cause is how the tiles behind a maximized pane were hidden. `.tile-node.tile-hidden { display: none }` collapsed
every tile to 0×0, which is what sets browser panes' native pages aside (the host's airspace logic hides a 0×0 page) but
also throws away the layout tree of every pane in the tab. Restoring turned nine heavy panes (agent documents with
virtualised transcripts, terminals, an editor) back into layout and painted them in one frame — the 301 ms. Maximizing
was cheap (17 to 30 ms) because collapsing is cheap.

**Built, with tests:** a hidden tile keeps its layout, and only its leaf is hidden: `opacity: 0`, `pointer-events: none`
and the `inert` attribute on the tile (`tilelayout.scss`, `TileLayout.core.tsx`). Opacity is a group property — nothing
inside paints through it, so a descendant that sets `visibility: visible` (a settings Reset button does) cannot escape
it, only the leaf is recomputed, and a restore is one compositor change — and `inert` keeps the hidden pane's controls
out of the tab order and off the pointer, which `display: none` used to do. Only the leaf is targeted
(`.tile-node.tile-hidden > .tile-leaf`), so the maximized pane's own leaf, moved into the magnify overlay, is not hidden
with the tiles it left. A browser pane cannot be hidden by CSS, so every tab behind a maximized pane is dormant in the
one visibility signal (`pane-magnify-hidden.ts` folded into `pane-tab-visibility.ts`, set by `pane-leaf-state.ts`'s
`useOffscreenMembers`), which collapses its native page to 0×0 exactly as a minimized pane's does. Two panes stay on
screen while another is maximized and stay active: the maximized pane itself, and a pinned pane the pin layer draws while
a pane of its own tab is maximized (`drawnInLayer`, pin-layer.tsx), whose leaf the pin layer holds. Restore is now a
compositor change on boxes that never moved; nothing behind the restored pane is laid out or resized, so the
`ScrollFollow` observers do not fire either.

`visibility: hidden` was the first hiding tried: it also keeps the layout, but it is inherited, so hiding thirteen tiles
recomputed the style of every descendant in them, and the layout read that moves the magnified leaf (`moveLeaf` /
`scrollPositions`) paid for all of it — 21 → 120 ms in that read, and maximizing became slower than with `display: none`
(worst frame 84 → 167 ms). Opacity does not inherit, which is why the build hides with it. The click lab's before/after
numbers for this design are in the PR that built it (#9805).

Keeping their layout means a pane behind a maximized one would lay out on every frame of a window resize, the starvation
a minimized pane's content is already spared (`window-resize.ts`). Such a pane takes the same path: it is marked
`tile-magnified-away.tile-resize-skip`, which hides its layout with `content-visibility` while the window resizes, and it
catches up one pane per idle period after the resize settles.

**Not changed:** the restore's handler (`restoreMaximizedNode`, already local in the click and not dimmed, §5.3), the
geometry, the focus move, and the layout send after paint. The fix is the hiding technique, not the control path.
`tilelayout.magnify-restore.test.ts` keeps the hiding rule a visibility toggle.

### 5.3 What step 4 built: Minimize and Maximize answer in the click's frame

A Close starts its own exit in the click's frame since step 2's follow-up. Minimize and Maximize did not: the click's task made the layout change, which gives every pane its new size, and the next frame paid for all of it. Reading the code gives the frames from the click (frame N) to the first visible change: a Minimize with 24 panes or fewer glides, but the glide waits in `whenFramesFlow` for two animation frames and, after a late frame, up to `SEED_WAIT_MAX_MS` (400 ms), so its style starts in frame N+2 at best and its first changed paint is N+3 (three frames, about 50 ms at 60 Hz, idle); with more than `REFLOW_MAX_PANES` (24) panes, and for every Maximize, nothing glides, and the first visible change is the frame that lays out the whole change, as long as that layout takes. One run of the click lab on a development build with 25 panes agrees: the click's handler took 0 ms, and the click-to-paint median was 132 ms for a chip and about 1 s for a merge, with seconds of long tasks around it.

Built, with tests: the header's Minimize and Maximize (not the Restore from a maximized pane, whose tile is not on screen, nor a chip's restore, whose tile is not the pane the person sees, nor a pane that is not in the tree) mark the pane's tile in the click, `layoutControlMark.ts`: its opacity goes to `CONTROL_MARK_OPACITY` on a transition, a compositor-only change that does not wait for the main thread. The layout change (`minimizeNodeToggle`, `magnifyNodeToggle`) is an after-paint step (`afterControlPaint`) and runs after the frame that draws the dim, in a task of its own; the dim ends right after it, so a ghost that takes the place of a pane that merged away carries on from the opacity the dim has reached (`markedGhostCarryMs`, mapped from the dim's own time to the ghost's, not copied), as a closing pane's does. A second click on the same control before the frame replaces the first, so a double click maximizes once. The cost, as with Close: when the page is idle, the change itself arrives one frame later.

## 6. What the operator decides, with a recommendation

- **D1. Build step 1 (the timing line) first, and decide on the numbers.** Recommend **yes**: the code says the path is mostly clear, so the cause of the operator's click may be the busy page, and only the line shows that on their build.
- **D2. The budget.** Recommend **100 ms and 50 ms as warn-only**, to be changed after a week of lines, not failing anything.
- **D3. A browser pane's Close: keep the up-to-1000 ms leave-prompt wait before the pane leaves?** Recommend **keep it** (a page with an unsaved form must be able to say so), and show the closing state as today; only a person can say a lost form is worth a faster close.
- **D4. Close with rollback: the pane leaves at once and returns, with a flash, if srv refuses?** Recommend **yes**, since srv still holds the block and the reconcile path exists; the alternative (wait for srv) is what the closing indicator spec replaced.
- **D5. One API for the three pane controls and the window's, then the other gestures one by one.** Recommend **yes**, as asked, with the guard in (b) kept narrow (a folder, not the whole layout).
- **D6. The window's Close: skip the srv agents check when the settings never warn.** Recommend **yes**; no behaviour change, since the check only feeds the warning.

## 7. Not in scope, and not looked at

Not in scope: the tear-off path (its own audit, #48664/#48665), keyboard shortcuts for the same actions (they would use `runControl` once built), mobile. Not looked at: the srv saga's per-block teardown for terminals and browsers past its entry points, the host's native browser destroy after `Closing`, `_docTabsSaver.flush()`, the browser's rect sync on magnify, `toggle_maximize_hwnd`'s thread, the time a non-parked agent takes to wind down, and any timing of a control click on a build that carries #8289.
