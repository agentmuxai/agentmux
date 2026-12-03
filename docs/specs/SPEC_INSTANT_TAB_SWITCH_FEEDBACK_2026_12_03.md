# SPEC: Instant feedback on a window tab switch, cold or warm: show the destination in the click frame, finish the work after

**Status:** active. Built in section 4.1 and the first half of 4.2 (PR #PRNUM); 4.4 was measured and not built (see its last paragraph). Task #48838 (continues #48725).
**Author:** Jory. **Builds on:** `SPEC_WINDOW_TAB_SWITCH_DRAW_ON_INTENT_2026_11_12.md` (agent panes drawn ahead on pointer intent), `ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md` §5.2 (warm tab shown from the switch intent), and the pane shells-first turns (`frontend/app/block/mount-turns.ts`, PR 8864).
**Lane:** panes and tabs (Camper), perf (Hollis owns the drawing-side stall, #48811: message Hollis before touching paint code).

## 1. The rule

A click, a key or a tap is answered in the next frame, whatever the work behind it costs. If the work is slow, the answer is the destination in a loading state, and the work finishes behind it. Nobody waits on a blank or unchanged screen for a thing they already chose.

For a window tab switch this means: the destination tab is on screen in the frame that follows the click, with its panes as shells (frame, header, loading cover), for a tab shown before (warm) and for one never shown in this window (cold) alike. Pane bodies then fill in, the focused pane first. The same rule applies to every other interaction; section 8 says how this spec carries it beyond tabs.

## 2. Research: what the standards say

- Response budget: feedback inside 100 ms of the input, ideally showing the target state itself (RAIL, web.dev). Between 100 ms and 1 s, show that something is loading, and a skeleton of the real layout beats a spinner. Past 1 s, show progress.
- Interaction to Next Paint (INP) splits an interaction into input delay (main thread busy when the input arrives), processing time (the handlers), and presentation delay (style, layout, paint of the result). "Good" is 200 ms or less at the 75th percentile; the sub-budgets sometimes quoted are about 40 ms of input delay and 60 ms of presentation delay. They are rules of thumb, not official limits.
- Optimistic UI: draw the expected result at once, send the request, and undo with a visible reason if it fails. Do not use it for destructive or irreversible actions; a tab switch is neither.
- Keep the main thread free: split work over 50 ms, draw the visible change first, then yield (`scheduler.yield()`, Chrome 129 and later, with a `setTimeout` fallback) before storage, network and bookkeeping work. Avoid forced synchronous layout (a layout read right after a style write), and limit the reach of style and layout with `contain` and `content-visibility`.

Sources: web.dev RAIL and INP guides; Smashing Magazine, "True Lies of Optimistic User Interfaces" (2016) and "Introducing RAIL" (2015). Secondary summaries were used for the sub-budgets; the official pages should be re-read before a number goes into a test.

## 3. Today, in the code (origin/main `fe8e7949`)

All window tabs are mounted at start, hidden. A switch runs `setActiveTab` (`frontend/app/store/tab-actions.ts`), which sets a switch intent, holds a reveal gate for a cold destination, and awaits the `SetActiveTab` call. `workspace.tsx` shows the destination from the intent only if it is warm (`resolveDisplayedTabId` in `window-tab-visibility.ts`: "a cold destination still waits for the backend and its reveal gate"). A cold destination is shown after the backend commits, inside a view transition, and its shells are drawn a frame later.

Measured on the operator's own build (0.60.52, 8 switches: 2 cold, 6 warm):

| | cold | warm |
|---|---|---|
| click to swap | 2.2 to 2.6 s | 0.30 to 0.43 s |
| click to first frame | 2.1 to 2.3 s | 0.23 to 0.34 s |
| click to shells drawn | 1.5 to 1.9 s | not applicable |
| longest single task | 0.8 to 0.9 s | 0 to 0.07 s |

(Another set of 12 switches on the same version gave a cold swap near 1.1 s and warm swaps of 0.26 to 0.40 s; the cold figure moves a lot with the load of the moment.)

In the frames of those switches 68 percent of script time was forced layout (1.9 s of 2.8 s). The main costs: the view transition's update callback (about 0.7 s, all in the two cold switches), the layout-stack message handler (0.65 s, 0.6 s of it forced layout), a window-identity promise handler (0.26 s), a document click handler (0.2 s), the focus refocus after the switch (0.1 s). The main thread was also busy for a median 0.23 s (up to 0.76 s) in the second before the click, with up to 55 updates arriving in that second, so even a cheap click frame starts late.

**Where the wait is: the page, not the backend.** The `SetActiveTab` call took 0.6 to 2.0 s as the page saw it (`rpc=`), and the page's main thread was blocked for 73 to 97 percent of that time (`main-blocked=`: for example 1.88 s of 2.04 s on the slowest cold switch). The backend logged no slow `SetActiveTab` (over 200 ms) at all on that day. So the reply was waiting for a blocked page to read it; the backend did not hold the switch. Two consequences: the page must not wait for the reply to draw (4.1), and the backend's order of work still matters, because it is the one thing in the chain that can be made structurally immediate (4.4).

Two separate gaps, then: the cold path does not draw from the intent at all (INP processing and presentation), and the page is often busy when the click lands (input delay). Warm switches already draw from the intent; theirs is the second gap.

## 4. Design

### 4.1 A cold destination is displayed from the intent too

`resolveDisplayedTabId` returns the intent for any tab that exists, warm or cold. The destination shows in the click frame as its shells; the existing turn scheduler (`mount-turns.ts`) gives bodies their turns, the focused pane first. The reveal gate stays only where it protects something real. A cold tab no longer waits for the gate, because the shells and covers already hide the un-laid-out bodies (`content-visibility: hidden` on `.block-content` until a pane's turn).

No view transition for any tab switch. A cross-fade is a delay by another name (the warm path already skips it), and its update callback is the largest single cost on a cold switch.

There is no snap-back design here. The switch is made one-way by construction (section 4.4): the page only shows a tab it already holds in its workspace copy, and the backend commits that choice at once and finishes the rest afterwards, so there is no ordinary case in which the choice is taken back. The two real exceptions are handled without a visible reversal:
- The tab was closed in the meantime (another window, another agent): that is a tab close, and it already has its own path (`beginClosePromotion` shows the tab that takes over, in the same frame).
- The backend cannot save the choice: the switch stands on screen; the save is retried and logged, and only a failure that persists is reported to the person, as a notice about saving, not as a changed tab.

Rapid switching follows the existing intent chain (`switchChain`): only the last intent is shown, and the backend is told only the last one.

### 4.2 The click frame is cheap and the page is free to run it

- The switch's own work in the click task is limited to: set the intent, flip the tab visibility, and mark the pill. Nothing in that task reads layout.
- The caret and focus go to the next frame (`requestAnimationFrame`), then yield; the refocus and the layout read after the swap (`getBoundingClientRect` in `workspace.tsx`) move out of the click's frame.
- Work that is not needed to draw the destination (window identity fetch handling, per-pane stats, non-visible tab updates) yields to a pending input. First candidates, in the order the log ranks them: the layout-stack message handler, the window-identity handler, the document click handler.
- Updates for a hidden tab's panes are batched and applied when the tab is next shown or when the thread is idle, whichever comes first, so the burst before a click costs the click nothing. Hollis's drawing-side work (#48811) and this item share files; sequence them with Hollis.

### 4.4 The backend commits the switch first and defers everything else

The switch is an in-memory change of one id. Today `handle_set_active_tab` (`crates/srv/src/server/service/tab_lifecycle.rs`) does, before it answers: the reducer step, a synchronous SQLite write of the event, the publish of the events to every subscriber, and a read and serialisation of the whole workspace object for the reply. The new order:

1. Commit: the reducer step under the reducer lock, nothing else in front of it. The call is taken ahead of queued background work (a short fast lane for tab switches, so a burst of agent traffic cannot queue in front of it).
2. Answer at once with the minimal reply (the active tab id and the workspace revision); the client already holds the workspace object and gets later changes through the usual update events.
3. After the answer, on the background path: the SQLite write, the event fan-out (focus nets, presence, mobile and LAN mirrors, anything else subscribed to the event), and bookkeeping. A failed write is retried with a bounded back-off and logged, never silently dropped; on a clean exit the pending write is flushed first.

Anything in today's handler that a later reader needs before the write lands (a read-through read of the workspace) reads the reducer's in-memory state, not the database, so it sees the new active tab immediately.

**Result: not built.** A temporary line per switch, run on a copy of a real workspace (11 tabs, 91 panes), showed the whole `SetActiveTab` call (reducer, SQLite write and publish together) at 0.16 to 0.36 ms, with the write taking most of it (0.14 to 0.33 ms) and no wait for the reducer lock. Answering before the write would save about a quarter of a millisecond, so the order of the backend's work stays as it is, and the crash gap in the risks (an answer before the save) does not arise. The wait the page saw in `rpc=` was its own blocked thread, as section 3 says.

### 4.3 What stays

Pane tab switching, pinned panes (`PinLayer` shows with the displayed tab and its gate), the display watchdog, tab creation (the destination is built before it is shown) and the dormancy rules for agent panes are unchanged.

## 5. Acceptance

Measured the way the operator will try it, on a copy of their real tabs and agents (agents stopped), not in a lab:

- Click to first frame, cold and warm, is 100 ms or less at the median and 150 ms or less at the 95th percentile, from the existing `[tab-switch-swap]` and `tab-switch-dirty` lines.
- The destination's shells are on screen in that first frame; every body has painted within 1.5 s of the click for the largest tab, the focused pane first, and no pane shows a blank frame between its shell and its body.
- The backend answers a switch within 10 ms of receiving it at the median (the new per-switch debug line), with the save and the fan-out after the answer; a forced failure of the save leaves the new tab on screen, retries, and logs.
- No regression in the pane tab switch, a new tab, a closed tab (promotion), and tear-off and merge.
- Judgement is the operator's: they try it and say it is instant. Numbers are before and after on the same copy.

## 6. Tests

Vitest for `resolveDisplayedTabId` (cold, warm, chained, unknown tab), for the undo after a refused switch, and for the order of the focus and layout reads after the swap. The existing tests for `mount-turns.ts`, `tab-reveal.ts` and `window-tab-visibility.ts` stay green. A live run in a task dev build with the operator watching.

## 7. Risks

- Answering before the save means a crash in the gap loses the last switch (the window reopens on the previous tab). That is acceptable for an active-tab id and is bounded by the flush on a clean exit; it is stated here so it is a decision, not a surprise.
- Moving the write and the fan-out after the answer changes the order other agents and mirrors see events in. Subscribers of the active-tab event are listed in the build and each is checked for a reader that assumed the write came first.
- Showing a cold tab before the backend commit exposes any code that assumed the committed tab is the displayed tab (focus nets, pin layer, the display watchdog). The warm path already runs this way, which bounds the risk, but each reader of the committed tab is checked in the build.
- Forced layout moved out of the click frame still happens; if it lands in the next frame the cost is only moved. The log decides whether it is cut or merely moved.
- Part of the cost is a layout of the whole window (all tabs are kept laid out). If the trace shows that, the follow-up is `contain` on tab containers, a separate change.

## 8. Beyond tabs

The rule in section 1 is a review question for any interaction: what is on screen in the next frame, and what does the click task do besides drawing it? This spec changes the window tab switch only. Other surfaces that break the rule (a pane open, a pane close, a settings panel open, a menu) are filed as tasks to their owners, with the measured first-frame time, not changed here.

## 8a. Result

Measured on a copy of a real workspace (11 tabs, 91 panes, agents stopped), by the person using it, after the cold tab was shown from the click and the view transition was removed:

| | switches | click to swap | click to first frame | longest task |
|---|---|---|---|---|
| cold | 6 | 50 to 140 ms | 35 to 87 ms | 0 ms |
| warm | 14 | 41 to 115 ms | 31 to 95 ms | 0 ms |

Before the change, on the same tabs: cold 400 to 800 ms (shells-first only) and 1.1 to 2.5 s (before it); warm 90 to 220 ms in the same build and 260 to 430 ms before. The person said it looks good.

## 9. Open questions

1. The 1.5 s bar for the last body: is it right for the largest tab? (Recommendation: keep it until measured on the copy of real tabs.)
2. Should hidden tabs stop receiving updates entirely, rather than batching? (Recommendation: batching first; it is reversible and keeps agent panes current.)
3. Is losing the last tab switch on a crash between the answer and the save acceptable? (Recommendation: yes, with the flush on a clean exit.)
