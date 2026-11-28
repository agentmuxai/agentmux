# Command palette: what stands between the press and the picture (task #48805)

**Status:** approved; built in the PR that adds this file (#48806): the overlay's first rectangle after layout, the close after the paint, no entry animation, the per-key and per-open fixes of §3 items 1 to 7, and the guard of §4 (`frontend/perf/instant-path.ts`, `command-palette.instant.test.tsx`, `scripts/check-instant-path.mjs`). Not built: the profile run on a testbed host (§5 question 6) and the runtime lines' first reading on an installed build.
**Date:** 2026-11-28. Read against origin/main `d8c685ef52`.
**Ask:** an audit of the command palette so that it is instant (open, typing, arrows, Enter, Escape), with a guard, built like the one for minimize, maximize and close, that keeps it so.
**Model:** the tear-off audit (`docs/reports/REPORT_TEAR_OFF_LATENCY_AUDIT_2026_11_24.md`) and the control-path spec for minimize, maximize and close (task #48769).

Marks: **M** measured, in a log line I quote; **R** read in the code (file named); **I** inferred, not measured; **N** not looked at. No run was made: everything is from the code and from the host logs of the installed builds on one developer machine (0.60.41 to 0.60.45, four days).

## 0. What this found, in one paragraph

The palette is already built the way the budget asks: it loads before the first press, mounts in the key's own task, builds 24 rows first and the rest after the paint, sorts once per open, and has its own open and keystroke measures. **And on that machine it still takes 333 to 566 ms from the press to the picture, every time the app logs it (9 times in 4 days), and closing it takes 250 to 410 ms more.** In all 9 opens the same line follows: the page's own keydown (or click) listener ran 271 to 484 ms, of which **260 to 444 ms was a forced layout**. The log does not name the function that forced it, but the code has one candidate that fits (§2.1): a rectangle read in the open's own task, after the page was made inert, which has to lay out every pane on screen. The tests that guard the palette cannot see it: they replace that code with an empty function (§4). The open, the close and Enter share the cost; typing does not show in any log.

## 1. The path today, for each moment

### 1.1 (a) Press or click to the first painted frame

| # | Step | Runs | Where the record puts it |
|---|---|---|---|
| 1 | The key reaches the page's keydown dispatcher; `view:command-palette` runs `openCommandPalette()` (`keymodel.ts:50`). The menu's and the logo's items call the same function (`command-registry.ts:605`) | page | R |
| 2 | `markStart("palette-open")`; the palette's code is already loaded (`preloadCommandPaletteWhenIdle`, within 5 s of start; a press before that waits for the load once) | page | R. N: how often a press beats the preload |
| 3 | `dismissAnchoredPopovers()`, then `openModal(CommandPaletteModal)`: a signal write, so the modal host renders it in the same task | page | R |
| 4 | The component runs: `usePaletteResults` builds `available` (every registry entry plus one per agent, filtered by `when`, sorted once with one collator), `arranged`, `rows`, the first 24 row elements, the agent seats memo; `useBuiltRows` | page | R. The cost is not in any log (N); the open's `[perf]` lines never name it |
| 5 | `Modal`'s open: `caret.remember()`; **`acquireRegionLock(document.body)` sets `overflow:hidden` on the body and `inert` on every other child of the body**; `push` on the modal stack; `setMounted(true)`; the Portal appends the panel | page | R |
| 6 | **`usePaneOverlay(panel)`, mounted with the modal: its `onMount` calls `update()` at once, which is `getBoundingClientRect` on the panel (`pane-overlay.ts:570`, `rectFromElement` at `:390`) and then `sendClip()` to the host (`browser_panes_set_overlay_clip`)**; it also starts a ResizeObserver, a MutationObserver on the panel's style and a hidden-tab watcher | page, then host | R for the code; **M** for the `sendClip` call: 6 of the 9 opens have a `browser_panes_set_overlay_clip` line of 102 to 141 ms stamped in the same millisecond as the open (host 0 to 4 ms of it, the rest the page not answering) |
| 7 | `onMount`: `disableGlobalKeybindings()`, a microtask `inputRef.focus()`, `markOpenPainted()` (a rAF, then a timer, then the end of the `palette-open` measure) | page | R |
| 8 | `caret.opened` → a rAF that focuses the panel's first focusable (the search line) | page | R |
| 9 | The panel's own entry animation: `modal-pop-in`, opacity 0 to 1 and scale .96 to 1 over `DURATION_QUICK_MS` = **120 ms** (`modal.scss:131`, `motion/tokens.ts:14`). The backdrop's is off (`data-backdrop="none"`) | compositor | R |
| 10 | After the first frame (a rAF, then a `MessagePort` task): the next 60 rows, `markCutLabels` (a layout read of every row's label), the seats read (`ListAgentDefinitionsCommand`, a timer) | page, srv | R. M: two `long-frame` lines whose slow listener is a `MessagePort.onmessage` in the palette's own chunk, each with a forced layout (46 ms on 2026-11-25 19:54:42, 32 ms on 2026-11-28 11:48:07), each right after a slow open |

**Measured, end to end (the app's own `palette-open` line, which logs only when over its 50 ms budget).** 9 lines in the logs of 0.60.41 to 0.60.45 (none in 0.60.43 and 0.60.44):

| Open | palette-open | The listener the same frame blames | Forced layout in it |
|---|---|---|---|
| 1 | 408.7 ms | keydown, 345 ms | 336 ms |
| 2 | 416.8 | keydown, 352 | 344 |
| 3 | 429.0 | keydown, 362 | 351 |
| 4 | 510.6 | keydown, 425 | 414 |
| 5 | 566.2 | **click** (a menu item), 484 | 444 |
| 6 | 480.1 | keydown, 406 | 396 |
| 7 | 334.9 | keydown, 271 | 260 |
| 8 | 333.5 | keydown, 272 | 265 |
| 9 | 553.6 | keydown, 453 | 441 |

What this does and does not say. **It says** that the opens the app logged were 333 to 566 ms (median 429), that in all nine the cost sits in one event listener, and that 260 to 444 ms of it is a forced layout. **It does not say** how often an open is fast: nothing is logged under 50 ms, so the logs hold no count of opens and no share of slow ones. The nine are the only ones above 50 ms in four days; none falls between 50 and 333 ms, which fits a cost that is either absent or large. Whether a cheap open was 10 ms or 45 ms is not recorded. The line also ends at the first frame after the task, so it does not include the 120 ms of the entry animation (step 9).

### 1.2 (b) Each typed character to the filtered list

1. `keydown` on the palette's container → `handleKeyDown` → `keyIntent`. **`keyIntent` computes `rowsPerPage(list)` for every key it is given, typed letters included, before it looks at which key it is** (`command-palette.tsx:70`): a `querySelector`, then `offsetHeight` and `clientHeight` (R). Both are layout reads, so a typed letter forces the layout when the page is dirty, and a page with agents streaming is dirty all the time. I did not find a log line that names it: **I**.
2. `input` → `applyQuery`: `batch(setQuery, setSelectedIdx(0), restart)` and `list.scrollTop = 0`. `searchCommands` is `literalFirstSearch`: a lower-case scan of 5 strings per entry (label, keywords, detail, category, id) over every entry, **and when no entry contains the query, a new `Fuse` index built over all of them on that keystroke** (`fuzzysearch.ts`: "Builds a fresh Fuse index per call"). So a typo, or the first character of a misspelling, costs an index build per keystroke. R. N: how long on a list of this size; the file's own comment says it was sized for ~25 entries, and the list is now 70 commands plus one per agent.
3. The rows are keyed by command id and updated in place; at most 24 are built at once; the rest follow a chunk a frame after the paint (R, and the existing tests prove it).
4. After the paint, `watchCutLabels.schedule()` reads every label's `scrollWidth` and `clientWidth` once (R; M above for its cost when it follows an open).

**Measured:** the app logs a `palette-keystroke` line when script time exceeds 16 ms. **There is none in any log** (0 lines; 0.60.41 to 0.60.45), so no typed character has taken over 16 ms of script. It does not measure the layout the keystroke forces (step 1) or the paint that follows. One `document.oninput` long frame in 5 days, of 119 ms, with 8 ms of script, is not tied to the palette (I did not find what it was). **So for typing the record says: script is fine; the frame after it is not measured.**

### 1.3 (c) Arrow keys

`keyIntent` → `selectionAfterKey` (wraps at the ends) → `buildThrough` (builds past the built rows when a key jumps) → `setSelectedIdx` → `keepRowInView`: `scrollTop = 0` for the first row, else `scrollIntoView({block:"nearest"})` on the selected row (a layout read and a scroll). Every arrow press also runs `rowsPerPage` as above. R. No log line for it (N), so **inferred** only: one forced layout per press.

### 1.4 (d) Enter to the action starting, and to its first effect

1. `keydown` → `executeSelected`: `close()` first, then `runPicked`: `rememberCommand` (a `localStorage` write and a signal), then `setTimeout(0)` → `cmd.execute`. R.
2. **`close()` is the whole close of §1.5, in the same task as the Enter key, and the command waits for it.** So Enter to the action starting is the close's cost plus a timer tick. I: the log does not say which key was pressed, but a keydown listener of 255 to 411 ms with a forced layout of 249 to 398 ms appears 2 to 8 s after an open in 6 of the 9 cases (§1.5).
3. The action itself differs by command and is **N**: an "Open …" runs `openPane` (a layout write, and its own work), an agent row awaits `AgentOpenPanesCommand` (a srv call) before it shows the pane (`palette-agents.ts` `openBlockOf`), a key command awaits a dynamic import of the dispatcher first (`palette-key-commands.ts` `runGlobal`). The agent row is the one with a wait the person sees: an awaited srv call before anything moves (R).

### 1.5 (e) Escape (and Enter) to closed

`Modal`'s keydown (Solid's delegated handler, `#document.onkeydown W`) → `onClose` → `closeModalsOf` → `closeModal`: `fadeOutBackdrop` (skipped, no backdrop), `remove(id)`, **`releaseRegionLock(body)` removes `inert` from every body child and restores the overflow**, `setMounted(false)` (the 24+ rows, the effects and the three observers are torn down; the overlay's cleanup calls `sendClip()` again), and `caret.closed()` → a microtask `previousFocus.focus()` (or `ensureSelectionFocused`), a focus call on an element the page has just made live again. R.

**Measured:** the same slow listener (`#document.onkeydown W @ web`, Solid's delegated one) appears **2 to 8 s after an open, in 6 of the 9 cases**: 319, 333, 364, 371, 411 and 255 ms with forced layouts of 310, 326, 352, 367, 398 and 249 ms . I read these as the palette's own Escape or Enter because of the timing; the line does not say. I did not check the three others (N).

## 2. What the palette does before first paint

### 2.1 The one that matters: a rectangle read in the click's own task

Steps 5 and 6 of §1.1 are the only before-paint work in the whole open that is both **large for the page** and **not needed to draw the palette**. The page is made inert (every body child gets an attribute and a style invalidation reaches the whole document), and in the same task `usePaneOverlay`'s `onMount` reads the panel's `getBoundingClientRect`, which makes the browser lay out everything that is dirty now: every pane, and every streaming agent's transcript. The read exists so the host can cut a hole in native browser panes under the panel; it does not change what the palette looks like.

- The code matches the log: a forced layout of 260 to 444 ms inside the same listener, with a `browser_panes_set_overlay_clip` call stamped in the same millisecond in 6 of 9 (the others fell outside the lines I read: N).
- **What is inferred, not shown:** that this read, and not another one in the open path, is the forced layout the logs blame. The logs say "forced layout" and the listener, never the function. Other layout-touching code in the same task: `caret.remember`, `dismissAnchoredPopovers`, the first `inputRef.focus()` (a microtask in the same task), `acquireRegionLock` itself. **I ranked the overlay read first because nothing else in that task reads a rectangle, and because the same function shows in the control-path profile of Close (`rectFromElement`, 22 ms).** One run with a profile that names the caller would settle it (§5, question 6).
- The panel is `zoom`ed and `container-type: inline-size`, so the read is not cheap even for the panel: but the cost the logs show is the page's, not the panel's.

### 2.2 The rest, with what the record says

| What | Before paint? | Cost on record |
|---|---|---|
| Lazy imports | No, the code is loaded after startup (`preloadCommandPaletteWhenIdle`). A press before that waits for it once | N |
| Building the list | Yes: `commandRegistry.all()` (the registered entries plus the widget bar's provider), `isCommandAvailable` on each (`when` functions, some read the focused pane), agents, one sort | N: no timing. The test file says a sort of several thousand entries is the budget (<16 ms) |
| First 24 rows | Yes | N. The existing test proves 24, not the time |
| Agent entries and seats | Entries yes; the seats read goes after the first frame (`setTimeout 0`), and a change replaces the list under a person who is typing only if it differs | R |
| Fuzzy fallback | Per keystroke, when nothing contains the query; builds a new index each time | N |
| Forced layout reads | The overlay rect (§2.1); `rowsPerPage` and `scrollIntoView` per key (§1.2, §1.3); the cut-label read after each paint | M for the overlay's frame; I for the others |
| Awaited host or srv calls | **None before paint** (the `sendClip` call is not awaited); an agent row awaits srv after Enter | R |
| Store reads | The registry, the agent runtime rows, `palette:recent` (`localStorage`, read once at module load) | R |
| Focus | Two attempts (a microtask, a rAF), both before the first frame | R |
| Animation | 120 ms opacity and scale on the panel. The first frame is at about 0 opacity | R. See §3, item 5 |

## 3. Where it breaks "instant", with the small fix for each

The budget is a proposal: **the first painted frame within 100 ms of the press, no frame over 50 ms while typing** (the existing code uses 50 ms for the open and 16 ms of script for a keystroke, which is stricter, and it logs only above them).

| # | What breaks it | Measured or inferred | Small fix | Size |
|---|---|---|---|---|
| 1 | The overlay rectangle is read in the open's task, after the body was made inert | **M** that the task has a 260 to 444 ms forced layout; **I** that this read is it | Let the overlay take its rectangle from the ResizeObserver it already starts: the observer's first callback runs after layout, in the same frame, with no forced layout, and it calls `update()`. Skip the synchronous `update()` in `onMount` when the element is in a modal that has no backdrop (or for every overlay, but then every menu changes: the owner of `pane-overlay.ts` decides). The clip then goes to the host in the frame that draws the palette, as it does now minus the wait | about 10 lines in `pane-overlay.ts` and a test |
| 2 | Closing does the mirror: the lock release, the overlay's cleanup `sendClip`, and a `focus()` all in the key's task, with the page dirty | **M** 249 to 411 ms in 6 cases; **I** which parts | Release `inert` and restore focus after the frame that removed the panel (`afterNextPaint`, already in the palette's folder), and send the clip removal after it. The palette is gone from the screen in the key's task, as now | about 20 lines in `modal.tsx`, `modal-region-lock.ts` and `modal-caret.ts`; the modal host is shared, so this is not palette-only |
| 3 | `rowsPerPage(list)` runs on every key, typed ones included | **R** | Compute it only for PageUp and PageDown | 3 lines |
| 4 | A new `Fuse` index per keystroke when nothing matches | **R**; cost N | Build the index once per open from `available()` and reuse it for the keystrokes (the file's own comment says to hold it when the corpus grows) | about 20 lines |
| 5 | The 120 ms entry animation: the palette is fully there at 120 ms at best, so "within 100 ms" cannot be met with it on | **R** | `animation: none` on the palette's panel, or a fade of a few frames; it is a look, so it goes to the operator (§5, question 3) | 2 lines |
| 6 | The cut-label read after each paint is a forced layout of 32 to 46 ms, twice on record, each right after a slow open | **M** (2) | Read labels only for rows that were added or whose width changed (the ResizeObserver already reports the width), not the whole list each time | about 15 lines in `palette-cut-labels.ts` |
| 7 | Enter closes the palette and then runs the command; the command waits for the close | **R** | Fixed by item 2. An agent row's awaited `AgentOpenPanesCommand` before a pane is shown is separate: show from the rows already in memory, ask srv only when the agent is in no pane of this window | about 15 lines in `palette-agents.ts` |
| 8 | The agents' seats and the count are read after the paint, on every open | **R**, harmless | Nothing to do now | none |

**Not a cause, on the record:** typing (no `palette-keystroke` line), the row count (24 built at first), the search's sort (once per open), lazy import, an awaited call before paint (none).

## 4. The shape that holds it, and the guard

The shape is what the palette already says in its own comments, made a rule: **it paints from data in memory; anything that needs layout, the host or srv comes after the paint.** What is missing is that nothing enforces it. The three layers below follow the control-path spec (#48769), so there is one pattern.

### 4.1 Why today's tests cannot see this

`command-palette.fast-path.test.tsx` replaces `usePaneOverlay` with an empty function, `keymodel` with two empty ones, and the registry and the agents with arrays. Those are the parts of the open that cost 260 to 444 ms. Its budget test measures the search, arranging and grouping of a typed character (script time only) and the order of the build. It is a good test of the part that is already fast. A guard has to run the real modal, the real lock and the real overlay.

### 4.2 Layer (a): structure

One module for both (`frontend/perf/instant-path.ts`, the existing perf folder; the control-path spec's pattern, not renamed): `runInstant({ action, apply, after })`, where `apply` is what draws the result and **reads nothing from the page and awaits nothing**, and `after` is a list of steps that run after the paint, one per task. The palette's open becomes: `apply` = mount the panel with the first 24 rows from memory; `after` = the overlay rectangle and clip, the focus, the cut labels, the rest of the rows, the seats. The palette's close the same: `apply` = unmount the panel; `after` = release the lock, restore the focus, send the clip. There is no before-paint extension point: a new command source, a new row feature or a new modal part can add work only as an `after` step.

### 4.3 Layer (b): tests

1. **A palette open test with the real pieces** (`Modal`, `acquireRegionLock`, the real `usePaneOverlay` with a stubbed host), in the same DOM-stub style as the control-path spec: count calls to `getBoundingClientRect`, `getComputedStyle`, `offsetWidth`, `offsetHeight`, `clientWidth`, `clientHeight`, `scrollWidth`, `scrollHeight` and `scrollIntoView` from the key's synchronous run until the stub frame fires; **fail on any**. It fails today, on the overlay rectangle: that is its proof, and it is the proof by removal this team asks for.
2. **A deliberately slow source:** register a command provider and an agent source that take 200 ms each in a fake clock, and assert the paint callback ran before they did and that they did not run in the key's task. The same for a slow `ListAgentDefinitionsCommand`.
3. **The same for the keystroke and the arrow key** (a letter, ArrowDown, PageDown): no layout read in the handler; a no-match query builds no index (it counts `Fuse` constructions).
4. **The close:** from the key's run until the frame, no read, no `inert` removal, no `focus()`.
5. **A static check** (`scripts/check-palette-path.mjs`, or the same script as the control path's with a second folder): in the palette's before-paint files, fail on `await`, `RpcApi.`, `getBoundingClientRect`, `getComputedStyle`, `offsetHeight`, `scrollIntoView`, `new Fuse` outside an `after` step. The file list is small (the modal, its search, its rows).

### 4.4 Layer (c): runtime

One line per open and one per keystroke, on the shared format:

`[perf] palette click-to-paint action=open pane-kind=none ms=38 input-delay-ms=1 handler-ms=12 worst-frame-ms=16 items=94 panes=12`
`[perf] palette click-to-paint action=keystroke pane-kind=none ms=9 input-delay-ms=0 handler-ms=4 worst-frame-ms=9 items=94 matches=3 index-built=0`

`ms` is from the key's `event.timeStamp` to the frame after the one that painted (a rAF pair, as the control path's line does, so the entry animation is not in it; the animation's own 120 ms is a separate question). It is `console.info` at or under the budget and `console.warn` over it, and **the warn line names the frame's slowest listener and its forced-layout time**, which is what these logs lacked: today's line says only "palette-open 429.0 ms", and I had to reconstruct the cause from the lines around it. It also logs the pane count, because the cost follows the page and not the palette. A ring `__paletteTrace()` keeps the last 50. Two changes to what exists: log **every** open's line at `info` (so the logs hold a denominator), and measure the keystroke to the next frame, not to the end of the script.

**Shared with #48769:** the module, the budget constants (100 ms to the first paint; no frame over 50 ms in the 300 ms after), the line format (`[perf] <surface> <phase> ms=...`), the ring and the static check's token list. The control-path spec has these as its own; the proposal is to lift them into one file and use them in both.

## 5. Choices, each with a recommendation

1. **Build the fix for items 1, 2 and 5 first, with the guard (#48806)?** Recommend **yes**. Items 1 and 2 are the measured cost; the guard's first test fails today and passes after, which is the proof.
2. **Take the overlay's first rectangle from its ResizeObserver, for every overlay, or only for the palette?** The first changes menus, dropdowns and every modal (a shared file, owned by someone else). Recommend **the palette's modal only first**, then the rest on the same pattern once it is shown to work.
3. **Drop the palette's 120 ms entry animation (a fade of a few frames at most)?** It is a look. Recommend **drop it**: the palette is the surface where a press must show something at once, and it cannot be fully there within 100 ms with it. This one is the operator's.
4. **Should an open's cost be allowed to depend on the page (the panes' streaming), or must the palette be instant on a loaded window as well?** Recommend **instant on a loaded window**: the logs say the cost is the page's, and the operator runs a loaded window.
5. **Should an agent row show its pane from what the window already knows, and ask srv only when it is in no pane here?** Recommend **yes**; today an awaited srv call stands between Enter and the pane.
6. **One measurement, on a testbed host, before the build or inside it?** Question: which function forces the 260 to 444 ms layout in the open's task (§2.1 is inferred). Run: a build of current main with 12 agent panes streaming, one CPU profile of ten opens and ten closes with the callers reduced as in the control-path lab. **Proposed for a testbed host, not the developer's own machine**, about 15 minutes. Recommend **yes, as the first step of the build**, since item 1's fix is cheap to try and the profile can run on the same build before and after.

## 6. Not covered here

- How often an open is fast, and how fast: nothing under 50 ms is logged (§1.1).
- Any time on macOS or Linux, and on a window with few panes. The logs are one machine's, an installed build, a loaded window.
- The cost of building the list and the first 24 rows (no timing in any log; the tests do not time it).
- Each command's own cost after Enter (§1.4).
- Whether a press before the preload finishes is ever seen (a key held through startup).
- The host's side of `browser_panes_set_overlay_clip` (1 to 4 ms in the lines I read; the rest of the 80 to 140 ms is the page not answering).
- Search quality, and what the palette lists (the 2026-11-17 audit, `REPORT_COMMAND_PALETTE_AUDIT_2026_11_17.md`).
