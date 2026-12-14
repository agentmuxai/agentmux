# Report: a browser pane's focus bounced about ten times a second (the window-focus echo loop)

**Date:** 2026-12-14
**Author:** Korp@narko
**Status:** analysis and fix (the fix is in the PR that adds this file)
**Platform:** macOS seen; the code path is shared by Windows (Views panes) and Linux
**Symptoms reported:** a page in a Browser pane jittered, and a skip link ("Jump to content" on Wikipedia) showed and hid; with two windows open, clicking the background window activated it for an instant and the first window took the keyboard back.

## Summary

- **Cause.** The frontend's window-focus net (`installFocusFollowsSelection`, `frontend/app/store/focusManager.ts`) answers every window `focus` event, 100 ms later, by asking the host to give the selected browser pane the keyboard. When the pane cannot hold the keyboard, focus goes straight back to the app, which fires a new window `focus`, and the net asks again. Nothing in the chain recognised that the `focus` event was the echo of its own request.
- **Trigger.** On macOS a pane's page lives in an overlay window that has to become the key window for the page to keep focus. `give_pane_overlay_key` (`crates/cef/src/ui_tasks/platform_macos.rs`) asks for that with `makeKeyWindow`, and on one runtime the call did not take: the host logged `pane overlay made key ... is_key=false` on every request.
- **Effect.** About 340 pane-focus events a minute, constantly, while the window was idle. The page's focus came and went with each cycle (a page's `:focus` styles flicker). A second window's click lost to the loop, because the first window's next request took the keys back.
- **Fix.** The net ignores a window `focus` that arrives within 1.5 s of its own request (`WINDOW_FOCUS_ECHO_MS`). A real return to the window arrives after the person did something else and still works. A unit test covers it.
- **Scope.** See §2. The net has been in every release since 0.59.28; the loop needs a pane that can't take the keyboard, which is what the macOS CEF 160 dev runtime produced.
- **Why it got through.** See §3: the net's tests mock the pane's `giveFocus`, so none can show a request that fails to hold; no check counts focus events.
- **Prevention.** See §4: a test for the echo (added), and a loop warning in the host when one window logs more than a set number of pane-focus requests a minute (proposed, not in this PR).

## 1. The chain, with evidence

Evidence below is from the host log of a long-running macOS dev build of the CEF 160 runtime branch, which had a browser pane selected and nobody using it. Times are offsets from the first line shown.

| offset | log line (shortened) | meaning |
|---|---|---|
| 0 ms | `[ipc] input_select win=main <pane>` | the frontend asks the host to select the pane |
| +0 | `[input] win=main select(pane): have=app -> pending(pane) fx=[focus-pane, verify]` | the window's input owner requests the pane |
| +0 | `[pane-focus] on_set_focus source=SYSTEM` | `set_focus(1)` on the pane's browser |
| +9 | `[input] win=main focus-gained(pane): have=pending(pane) -> pane` | CEF reports the pane has focus |
| +10 | `[pane-key] pane overlay made key ... is_key=false responder_ok=true` | the overlay did not become the key window |
| +10 | `[input] win=main focus-gained(app): have=pane -> app` | focus is back on the app |
| +11 to +50 | `[fe] [perf] attention active>watching focus=false`, then `watching>active focus=true` | the app page gets `blur`, then `focus` |
| +100 | `[fe] ... giveFocus closed=false page=true` | the net's 100 ms timer fires and gives the selection the caret: the cycle starts again |

The next cycle started 52 ms after the first, then 104 ms, then 96 ms. The counter of the machine's check requests had reached 28 thousand in the run.

The code at each step:

1. `installFocusFollowsSelection` adds `window.addEventListener("focus", ...)`. After `WINDOW_FOCUS_SETTLE_MS` (100 ms) it runs `ensureSelectionFocused("window-focus")` if the caret is on `<body>` and no press happened meanwhile. A browser pane's page holds the keyboard natively, so the app page's `activeElement` is `<body>`: the condition is met.
2. `giveBlockFocus` -> `focusBlockTarget` -> the browser view model's `giveFocus()` -> `browserPanes.focus` -> the host's `input_select`.
3. The host (`input_owner/machine.rs`) requests `FocusPane`. Because the app had focus again (`have=app`), a selection of the pane that is already wanted is a new request, not a no-op.
4. `focus_pane_browser` calls `set_focus(1)`; `give_pane_overlay_key` calls `makeKeyWindow` on the overlay. If the overlay is not key, Views gives focus back to the app within milliseconds.
5. The app window gets `focus`: step 1.

The host's own guard against pages that refocus themselves (`RESTORE_MIN_INTERVAL_MS`, 100 ms) covers the host's corrections of a page that took focus. It does not cover a selection asked for by the frontend, so it did not apply here.

**Code at fault:** the net (step 1) has no memory of having just asked, so it treats the echo of its own request as a person returning to the window. The runtime behaviour that fed it (an overlay that cannot be key) is separate, §4.

## 2. Scope

- **Frontend (the net):** `window.addEventListener("focus", ...)` was added in #4479 (first in 0.59.28) and the 100 ms settle in #4958. 103 tagged releases from 0.59.28 to 0.60.76 contain the net.
- **macOS overlay:** the input owner on macOS (#4987) and `give_pane_overlay_key` with its `is_key` log line are in the same releases.
- **What decides whether the loop runs:** whether a pane request leaves the app with the keyboard. On the CEF 156 runtime (the released 0.60.76), a dev window with a pane selected logged `is_key=true` on every request and showed no loop, in the frontmost case tried (two windows, real mouse, one pane). On the CEF 160 dev runtime the same host code logged `is_key=false` and looped. The CEF 160 branch changes the runtime pins only: it has no change under `crates/cef/src`, so the difference is the runtime.
- **Open:** whether an idle macOS app that is not the frontmost application also loops on CEF 156 (a request made while the app isn't active can't make the overlay key). The run to answer it is described in §6.
- **Windows and Linux:** Windows with child-window panes does not use this key-status path; the host log of a Windows 0.60.76 session of a full working day shows 13 pane focus events in total, so no loop there. Windows with Views panes and Linux use the same input owner as macOS, and the same net; they have no overlay-key step, and no loop has been observed on them.

## 3. Why it got through

- **The net's tests mock the pane.** `focusManager.test.ts` replaces the view model's `giveFocus` with a function that always returns true, so no test can show a request that does not hold. The 100 ms settle was added for a different failure (typing into a pane just clicked went nowhere, #4958); its test checks that one `focus` produces one request, not that a request's own echo produces none.
- **No host check counts focus.** The host logs each transition (`[input] ...`) but nothing compares the rate to a limit, so a constant 340 events a minute only shows to a person who reads the log.
- **Look checks are short and frontmost.** The macOS and Linux look check a visual change gets is a person clicking through a few states with the app in front. This loop needs a pane that fails to take key status and shows as a flicker of page styling, which a pane that holds focus never shows. On the CEF 156 runtime the failure didn't occur, so those checks could not have seen it.
- **The runtime upgrade is a pin change.** A CEF upgrade changes no host code, so no PR diff touches the focus path, and the checks it runs (build, start-up, a smoke test) do not exercise a selected pane left idle.

## 4. Prevention

- **Done here:** the net ignores a window `focus` within `WINDOW_FOCUS_ECHO_MS` of its own request; a test asserts five echoes ask nothing and a later return asks once.
- **Proposed, a follow-up:** a host warning when one window's input owner logs more than 30 pane requests in a minute (`[input] win=... pane focus is looping: n requests in 60 s`), with the machine suppressing a repeat selection of a pane that was already requested and did not stick. That turns an unseen loop into one log line the soak and the dev checks can grep for.
- **Proposed, a follow-up:** a soak or smoke check that leaves a browser pane selected for a minute and asserts the pane-focus count stays below a small bound.
- **CEF 160, overlay cannot become key:** if `makeKeyWindow` on a pane overlay does not take on the 160 runtime, pane keyboard focus on macOS does not work on it regardless of this fix: the page would not receive keys. The runtime branch's owner should confirm and either find what changed (visibility, parent/child ordering of the overlay, `canBecomeKeyWindow`) or file it for the runtime. This is not fixed in this PR.

## 5. The jitter on a page's skip link

A skip link is hidden until it has keyboard focus. A page that gains and loses focus ten times a second shows and hides it ten times a second, which is the symptom reported. That matches this loop on macOS. A Windows 0.60.76 session's host log for the same day has no focus loop, so if the same jitter was seen on Windows it has another cause; that is not established. The fix does not claim to cover it.

## 6. Still to confirm

- The idle, not-frontmost case on the released runtime (§2).
- The loop stops on the CEF 160 runtime with the fix applied (count of pane-focus events a minute before and after).
- Where the jitter was seen (macOS or Windows).
