# Report: browser pane focus bounced, and a second window's click was taken back (two causes)

**Date:** 2026-12-14
**Author:** Korp@narko
**Status:** analysis and fix (the fixes are in the PR that adds this file)
**Platform:** macOS seen. Cause A's code path is shared with Windows (Views panes) and Linux. Cause B is macOS only.
**Symptoms reported:**
1. A page in a Browser pane jittered, and a skip link ("Jump to content" on Wikipedia) showed and hid.
2. With two windows open, clicking the background window activated it for an instant, and the first window took the keyboard back.

They looked like one bug (code taking focus back after the person moved it). They are two, with different code and different triggers.

## Summary

| | A. window-focus echo loop | B. a pane registered under the wrong window |
|---|---|---|
| Symptom | focus bounces off a browser pane about ten times a second, constantly, while idle; a page's `:focus` styles flicker | a click on the second window is taken back by the first, within a millisecond |
| Where | `installFocusFollowsSelection` (`frontend/app/store/focusManager.ts`) | `SetPaneBoundsViewsTask` (`crates/cef/src/ui_tasks/pane_geometry.rs`) |
| Needs | a pane request that can't hold the keyboard (the pane's overlay can't become key) | two windows, and a pane whose bounds are re-measured while the other window is in front |
| Seen on | the CEF 160 dev runtime on macOS | macOS, with a second window |
| Fix | the net ignores the `focus` event its own request caused (`WINDOW_FOCUS_ECHO_MS`) | the bounds task uses the pane's own window, and makes a window key only when it is that window |

## A. The window-focus echo loop

### Chain, with evidence

The trace below is from a long-running macOS dev build of the CEF 160 runtime branch that had a browser pane selected and nobody using it. Offsets are from the first line shown.

| offset | trace line (shortened) | meaning |
|---|---|---|
| 0 ms | `[ipc] input_select win=main <pane>` | the frontend asks the host to select the pane |
| +0 | `[input] win=main select(pane): have=app -> pending(pane) fx=[focus-pane, verify]` | the window's input owner requests the pane |
| +0 | `[pane-focus] on_set_focus source=SYSTEM` | `set_focus(1)` on the pane's browser |
| +9 | `[input] win=main focus-gained(pane): pending(pane) -> pane` | CEF reports the pane has focus |
| +10 | `[pane-key] pane overlay made key ... is_key=false responder_ok=true` | the overlay did not become the key window |
| +10 | `[input] win=main focus-gained(app): pane -> app` | focus is back on the app |
| +11 to +50 | `[fe] [perf] attention active>watching focus=false`, then `watching>active focus=true` | the app page gets `blur`, then `focus` |
| +100 | `[fe] ... giveFocus closed=false page=true` | the net's 100 ms timer fires and gives the selection the caret: the cycle starts again |

The next cycles started 52, 104 and 96 ms apart. In that run the trace shows 326 to 351 pane-focus events a minute, for over an hour, until the loop stopped on its own.

The code at each step:

1. `installFocusFollowsSelection` adds `window.addEventListener("focus", ...)`. After `WINDOW_FOCUS_SETTLE_MS` (100 ms) it runs `ensureSelectionFocused("window-focus")` if the caret is on `<body>` and no press happened meanwhile. A browser pane's page holds the keyboard natively, so the app page's `activeElement` is `<body>`: the condition is met.
2. `giveBlockFocus` -> `focusBlockTarget` -> the browser view model's `giveFocus()` -> `browserPanes.focus` -> the host's `input_select`.
3. The host (`input_owner/machine.rs`) requests `FocusPane`. Because the app had focus again (`have=app`), a selection of the pane that is already wanted is a new request, not a no-op.
4. `focus_pane_browser` calls `set_focus(1)`; `give_pane_overlay_key` calls `makeKeyWindow` on the overlay. If the overlay is not key, Views gives focus back to the app within milliseconds.
5. The app window gets `focus`: step 1.

The host's own guard against pages that refocus themselves (`RESTORE_MIN_INTERVAL_MS`, 100 ms) covers the host's corrections of a page that took focus. It does not cover a selection asked for by the frontend, so it did not apply.

**Code at fault:** the net has no memory of having just asked, so it treats the echo of its own request as a person returning to the window.

### Scope of A

- **The net:** `window.addEventListener("focus", ...)` was added in #4479 (first in 0.59.28) and the 100 ms settle in #4958. 103 tagged releases from 0.59.28 to 0.60.76 contain it.
- **What decides whether it loops:** whether a pane request leaves the app with the keyboard. On the CEF 156 runtime (the released 0.60.76), a dev window with a pane selected logged `is_key=true` on every request and no loop, both with AgentMux in front and idle and with another application in front (zero pane-focus events a minute in both). On the CEF 160 dev runtime the same host code logged `is_key=false` and looped. The 160 branch changes the runtime pins only, with no change under `crates/cef/src`, so the difference is the runtime.
- **Windows and Linux:** Windows with child-window panes has no overlay-key step: a full working day of a Windows 0.60.76 session logged 13 pane focus events in total. Windows with Views panes and Linux use the same input owner and net but no overlay-key step, and no loop has been observed on them.

### Fix for A

The net ignores a window `focus` within `WINDOW_FOCUS_ECHO_MS` (1.5 s) of its own request. A real return arrives later and still asks. `focusManager.test.ts` covers it: five echoes ask nothing, a later return asks once.

## B. A pane registered under the wrong window

### Chain, with evidence

The trace is from the same macOS dev build, at a time when the loop in A was no longer running (zero pane-focus events a minute). Two windows were open, here called the first window and the second window. Presses alternated between them.

- A press on the first window worked: it became key and nothing took it back.
- A press on the second window did not: five of five times, within about 20 ms of the press, the trace showed the same four changes in under a millisecond: first window deactivated, second window activated, second window deactivated, first window activated, and the first window's input owner asked for the keyboard. Each time `[pane-key] press on a window that was not key: app activated, window made key` had just run on the second window.

The pattern says the press handler made the second window key and then something gave the keys back to the first window in the same dispatch.

The code that does it, in `swizzled_nsapp_send_event` (`ui_tasks/platform_macos.rs`): for a press on a window found in `PANE_WIN_TO_HOST`, it makes the window key, then calls `set_focus(1)` on the browser host stored for that window ("restore main browser focus so Blink doesn't drop the event"). `PANE_WIN_TO_HOST` maps an NSWindow to a browser host, and `SetPaneBoundsViewsTask` fills it in on every bounds update of a pane, with the host of the pane's window and the NSWindow `main_win` that its scan found.

The scan chooses `main_win` as the window AppKit reports as main (`isMainWindow`), or the first window on screen. That is the window in front, not the pane's window. With two windows open, when a pane of the first window has its bounds re-measured while the second window is in front, the first window's browser host is stored under the second window's NSWindow. A press on the second window then focuses the first window's browser, which activates the first window and takes the keys.

Evidence that the scan picks a different window: the bounds task logs the frame and window number of the window it chose, once per pane per run (`ObjC task overlay setFrame + z-order diag`). Over the whole run, 42 of 44 such lines name one window number (and one frame); two lines, a re-measurement of one pane about ten seconds before the first press pair, name the other window number and its frame, and the next re-measurement of the other panes, thirty seconds later, names the first again. All of these panes belong to the first window.

The same wrong window was also used for the key restoration at the end of the task ("restore main as key", run on every bounds change), so a layout change in a window behind another could make the front window key, and for the frame the overlay is placed by.

**Code at fault:** `SetPaneBoundsViewsTask` takes the front window for the pane's window. Everything else is correct once it is given the right window.

### Scope of B

macOS only (the code is `cfg(target_os = "macos")`). The `isMainWindow` pick and `PANE_WIN_TO_HOST` came in with #1819 (2026-06-27) and the file split #1891; the registration on every bounds update is the same since #2013. With one window the front window is always the pane's window, so it needs a second window and a bounds update while the other one is in front. It is in every macOS release that contains those PRs.

### Fix for B

`SetPaneBoundsViewsTask` takes the NSWindow of `window_label` from the registered window and uses it for the frame, the `PANE_WIN_TO_HOST` entry and the pane's registration. It makes a window key at the end of the task only when the scan and the pane's window are the same, so a bounds update in a window behind another never raises it. A divergence is logged once per task (`the window the scan picked is not the pane's own; using the pane's own`), so the next report shows whether it happened.

A second copy of the same scan exists when the overlay is first created (`creation_views.rs`, "pre-hide"). It only places the overlay frame, and the bounds task corrects it straight after, so it is left as is.

## Why it got through

- **A's tests mock the pane.** `focusManager.test.ts` replaces the view model's `giveFocus` with a function that always returns true, so no test could show a request that doesn't hold. The 100 ms settle was added for another failure (typing into a pane just clicked went nowhere, #4958); its test checks that one `focus` produces one request, not that a request's own echo produces none.
- **No check counts focus.** The host logs each transition but nothing compares the rate to a limit, so a constant 340 events a minute shows only to a person reading the log.
- **Look checks are short and frontmost, with one window.** The macOS and Linux look check is a person clicking through a few states. A needs a pane that fails to take key status, which the released runtime doesn't do. B needs a second window, a pane whose layout changes while it is behind, and a click on the other window; a second window is not part of the usual pass.
- **A runtime upgrade is a pin change.** No PR diff touches the focus path, and the checks a runtime change runs (build, start-up, a smoke test) don't leave a pane selected and idle.
- **B hid behind the older single-window design.** The scan was written when the app had one window; windows were added later with no test of a pane's registration against the window it belongs to.

## Prevention

- **Done here:** the echo test (A); the divergence log line (B).
- **Proposed, a follow-up:** a host warning when one window logs more than 30 pane requests in a minute, and a soak check that leaves a pane selected for a minute and asserts the pane-focus count stays near zero. That turns an unseen loop into one log line the soak and dev checks can grep.
- **Proposed, a follow-up:** replace the scan with the registered window everywhere on macOS (the pre-hide copy in `creation_views.rs`), and add the two-window pass (click each window as the background one ten times, with a browser pane in each) to the macOS look check.
- **CEF 160, the overlay cannot become key:** if `makeKeyWindow` on a pane overlay does not take on the 160 runtime, a page in a pane doesn't hold the keyboard on macOS regardless of these fixes. The runtime branch's owner should confirm and either find what changed (visibility, ordering of the overlay against its parent, `canBecomeKeyWindow`) or file it for the runtime. Not fixed here.

## The skip-link jitter

A skip link is hidden until it has keyboard focus. A page that gains and loses focus ten times a second shows and hides it ten times a second, which is what A does, and it matches the report. A full day's host log of a Windows 0.60.76 session has no focus loop, so if the same jitter was seen on Windows it has another cause. That is not established, and the fixes don't claim to cover it.

## Still to confirm

- A stops on the CEF 160 runtime with the fix applied (the pane-focus count a minute before and after).
- B: a press on the second window comes to the front and stays, ten of ten, in a dev build of the fix, with the divergence line in the log when it applies.
- Where the skip-link jitter was seen (macOS or Windows).
