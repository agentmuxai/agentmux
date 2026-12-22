# SPEC: Wheel edge skid — a nested preview absorbs a few wheel notches before the pane scrolls

**Status:** implemented — #4335 (2026-10-04), in `components/scroll-handoff.ts`
**Amended 2026-10-07:** §8 decision 4 is reversed for jekt and context-delivery boxes. Every capped transcript preview box now skids when its content fits, through one helper, `previewBox()`, and one SCSS mixin, `transcript-preview-box`. Operator's request; see [`docs/reports/REPORT_JEKT_COLLAPSE_AND_PREVIEW_SKID_2026_10_07.md`](../reports/REPORT_JEKT_COLLAPSE_AND_PREVIEW_SKID_2026_10_07.md) §2.2–2.3.
**Amended 2026-11-16:** a box holds the wheel only at an edge the wheel scrolled it to (§9). The skid on arrival (§1, second case) and the skid of a box whose content fits (§8 decision 4 and the 2026-10-07 amendment) are withdrawn: together they left dead spots in the wheel wherever a preview slid under a resting pointer. `skidWhenFits` is gone.
**Amended 2026-12-19:** a new gesture that starts over a preview skids at an edge, including when its content fits; a preview that slides under the pointer during an active gesture still forwards immediately (§9).
**Amended 2026-12-19:** a spent notched-wheel skid over the same preview re-arms when a new gesture starts after `SKID_GESTURE_IDLE_MS` (§10).
**Date:** 2026-09-27, revised 2026-10-04 against main before implementing (see §0)
**Author:** Camper (agent), at operator request
**Related:** `SPEC_TOOL_PREVIEW_SCROLL_CHAINING_2026_07_03.md` (the hand-off this spec
amends), `SPEC_AGENT_PANE_PREVIEW_CLEANUPS_2026_09_26.md` §2 (the shared hand-off it builds
on), `SPEC_AGENT_PANE_SCROLL_FOLLOW_STATE_MACHINE_2026_09_24.md` (pane follow / pin, must
not be disturbed), [`frontend/app/view/agent/components/scroll-handoff.ts`](../../frontend/app/view/agent/components/scroll-handoff.ts).

---

## 0. Revision, 2026-10-04

The first draft was written against a checkout that predated #3933 (2026-09-26), which had
already replaced the tool preview's own wheel listener with one shared hand-off,
`attachScrollHandoff` in `components/scroll-handoff.ts`, used by every capped box in the
conversation. So the draft's plan for a new controller (`wheelHandoff.ts`) and re-plumbing
four boxes was out of date. §3–§7 are rewritten against main: the skid goes inside
`attachScrollHandoff`, and no call site changes. §1 and §2 stand. The operator's answers
to the open questions are in §8, including two later changes: a skid of more than one
notch (tuned by feel, `SKID_NOTCHES`), and tool previews skid even when their content fits.

## 1. The problem

The agent pane (`.agent-document`) scrolls as a whole. A tool preview inside it
(`.agent-tool-overlay-log`) scrolls on its own, capped in height. When the wheel is turned
over a preview, the preview scrolls until it reaches its top or bottom. From then on the
very next wheel notch (one detent of the wheel's rotation) scrolls the whole pane
(`scroll-handoff.ts`, the Phase 2 hand-off of the 07-03 spec, shared since #3933).

That hand-off has no margin. Two cases feel wrong:

- **Scrolling a preview to its edge.** The notch that brings the preview to its top is
  followed immediately by a notch that jerks the pane. There is no moment where "the
  preview is at its top" is felt. A user reading upward overshoots out of the preview.
- **A preview arriving under the cursor.** While the pane scrolls, the cursor stays still
  and previews slide under it. A preview that arrives already at the edge in the scroll
  direction passes the next notch straight through, so it feels like the preview isn't
  there. A preview that isn't at that edge takes the notch instead. From the user's side
  the same gesture gives different results depending on the preview's hidden scroll
  position.

**The ask (operator, 2026-09-27):** when the cursor is over a tool preview and the next
wheel notch would leave the preview and scroll the pane, the preview absorbs that one
notch first. Scrolling up or down through a conversation, the wheel "skids" one notch at
each preview edge, then carries on.

## 2. Research: is there a best practice?

Yes, and it points the same way. Browsers don't hand a wheel over to the parent scroller
mid-gesture. They *latch*.

| Engine | Rule | Source |
|---|---|---|
| Chromium (our CEF 148) | A wheel scroll sequence latches to the scroller where it started. When that scroller hits its edge, the rest of the sequence goes nowhere; the parent scrolls on the *next* sequence. The sequence ends after about 500 ms without wheel events. | [Intent to Ship: Wheel scroll latching and async wheel events](https://groups.google.com/a/chromium.org/g/blink-dev/c/5jrqZmUBV9c); Chrome behaviour recorded in [lightpanda-io/demo#253](https://github.com/lightpanda-io/demo/pull/253) (a 1000 px wheel over a box with 416 px of travel leaves the page unmoved, and the page moves on the next wheel) |
| Firefox | "Wheel transactions": wheel events stay with the scroller they started on until 1500 ms pass without a scroll (`mousewheel.transaction.timeout`), or the pointer moves out of it. A scroller at its edge holds the parent back for the timeout. | [Gecko: Mouse Wheel Scrolling](https://wiki.mozilla.org/Gecko:Mouse_Wheel_Scrolling) |
| WebKit | Same latching idea. It released the latch too late once and was tightened so the next gesture always picks a scroller fresh. | [WebKit changeset 271730](https://trac.webkit.org/changeset/271730/webkit) |
| Apps re-implementing it in JS | Latch on the first event of a run, and keep it until 500 ms of wheel silence (Chromium's value), the pointer leaving the latched element, or that element being unable to scroll on the axis. | [pingdotgg/t3code#13405](https://github.com/pingdotgg/t3code/pull/13405), [blockeditor-org/be3#109](https://github.com/blockeditor-org/be3/pull/109) |

The CSS side is settled too: `overscroll-behavior: contain` stops the chain at a nested
scroller ([MDN](https://developer.mozilla.org/en-US/docs/Web/CSS/overscroll-behavior),
[CSS Overscroll Behavior Level 1](https://www.w3.org/TR/css-overscroll-1)). It is
all-or-nothing, with no "one notch of resistance". A skid can only be done in JS.

**What this means for us:**

1. The best practice is *resistance at the boundary*: the parent doesn't scroll in the
   same gesture that exhausted the child. Our current hand-off is the opposite. It
   forwards on every event at the edge, so it chains mid-gesture, which is the "jerk" the
   07-03 spec set out to remove in the first place.
2. Browsers measure that resistance in **time** (a 500 ms or 1500 ms idle gap). The
   operator asked for it in **notches**, and that's the better fit for a notched mouse
   wheel. A notch is a deliberate unit the user feels. Time-based latching makes a fast
   spin stop dead at every preview until the user pauses, which over a long conversation
   full of previews would be worse. So: **a fixed number of notches** (`SKID_NOTCHES`,
   tuned by trying it, §8) for a notched wheel, and the browsers' gesture rule for a
   trackpad, which has no notches (§4.3).
3. Chromium's async wheel events make every event after the first in a sequence
   non-cancelable. So for a box that overflows, the design doesn't depend on
   `preventDefault()`: the box carries `overscroll-behavior: contain`, so an event we
   choose not to forward scrolls nothing by itself. A box that fits gives `contain`
   nothing to act on, so there an absorbed notch is also cancelled (§4.3); the box can't
   scroll itself, so a non-cancelable later event costs at most a notch of pane scroll.

**What a notch is in the DOM** (Chromium on Windows, default settings): `deltaY = ±100`,
`deltaMode = 0` (pixels), and the legacy `wheelDeltaY = ±120` (Windows `WHEEL_DELTA`),
independent of display scaling. With "N lines per notch" set in Windows, `deltaY` scales
(33.3 px per line) but `wheelDeltaY` stays 120 per notch. "One screen at a time" sends
`deltaMode = 2`. A fast spin can coalesce into one event carrying ±240, ±360 and so on.
High-resolution and free-spinning wheels and precision touchpads send fractions of 120.
Sources: [Microsoft WHEEL_DELTA](https://learn.microsoft.com/dotnet/api/system.windows.forms.mouseeventargs.delta),
[MDN deltaMode](https://developer.mozilla.org/en-US/docs/Web/API/WheelEvent/deltaMode),
[mokuro-reader#277](https://github.com/Gnathonic/mokuro-reader/pull/277) (counting
detents, not pixels). Pane zoom scales CSS pixels, which is one more reason to count
notches with `wheelDeltaY` rather than `deltaY`.

## 3. Where it applies

Every capped box inside the conversation already goes through `attachScrollHandoff`, with
`overscroll-behavior: contain` on the box:

| Box | Renderer | Style |
|---|---|---|
| Tool preview `.agent-tool-overlay-log` | `ToolOverlayLog.tsx` | `_tool-overlay-portal.scss` |
| Jekt body `pre.agent-jekt-body` | `JektBubble.tsx` | `_document-nodes.scss` |
| Jekt raw payload (`.agent-jekt-raw pre`) | `JektBubble.tsx` | `_document-nodes.scss` |
| Context-delivery body `.agent-context-delivery-body` | `ContextDeliveryCard.tsx` | `_document-nodes.scss` |

So the skid reaches all four by changing the one helper. The dispatch result
(`.agent-tool-agent-result`) that the first draft called a dead end is no longer rendered by
anything: it became `.agent-tool-agent-report`, which sits inside the tool preview. Its CSS
rule is orphaned, and this spec leaves it alone.

Out of scope, as before: overlays, modals, pickers, the activity dock and the peek overlay.
They aren't inside the conversation flow, so there is no pane to skid into.

## 4. Design

### 4.1 Inside the shared hand-off

`attachScrollHandoff(el)` keeps its signature and its per-box `wheel` listener
(non-passive, as before, because forwarding calls `preventDefault()`). It adds:

- **One skid state per pane** (there's one pointer), in a `WeakMap` keyed by the pane's
  `.agent-document`. The skid needs to know which box the *previous* event was over, which
  one box's listener can't see on its own.
- **One passive pane listener** (capture phase, installed once per pane by the first box
  attached in it). A wheel over the pane but outside every box resets the state, so coming
  back to the same box is an arrival again. It never cancels, so it costs the pane's
  scrolling nothing. Boxes are tracked in a `WeakSet`.
- **A pure reducer**, `nextSkid(state, input) → { state, action }`, where `action` is
  `native`, `absorb` or `forward(deltaY)`. The listener reads the DOM, calls it, and
  applies the action.

### 4.2 State

```ts
interface WheelSkid {
    box: object | null;   // the box the last wheel event was over, or null
    dir: -1 | 0 | 1;      // sign of that event's deltaY
    phase: "armed" | "skidding" | "spent";
    absorbed: number;     // notches absorbed in this skid so far
    lastAt: number;       // timeStamp of the last wheel event over box
}
```

### 4.3 The rule, per wheel event over a box

Ignore, without touching state: `ctrlKey` (zoom) and `deltaY === 0` (a horizontal scroll).

1. **Arrival:** `box` or `dir` differs from the state's. The phase becomes `armed`.
2. **A box whose content fits** (`scrollHeight - clientHeight <= 1`) isn't a scroller:
   forward the event at once (as before) and leave the skid `armed`, so if the box starts
   overflowing later (its output grew) the next notch still skids, **unless the box opted in with
   `skidWhenFits`**. The tool preview does (§8, decision 4). A box that fits is at both
   edges at once, so every arrival over it skids, in either direction.
3. **Not at its edge in `dir`:** the box scrolls natively; set `armed`. Any movement off
   the edge re-arms the skid.
4. **At the edge:**
   - `spent`: forward `deltaY` to the pane (`pane.scrollTop += deltaY`, with
     `preventDefault()`), exactly as before.
   - **Notched input** (`wheelDeltaY` a non-zero multiple of 120, or `deltaMode` line or
     page): the skid is `SKID_NOTCHES` notches (currently three). Absorb notches until that
     many have been absorbed in this skid. If an event coalesced *n* notches and only *k*
     remain, absorb *k* and forward `deltaY × (n−k)/n` (the edge still shows its line).
     Once the skid is used up, `spent`.
   - **Continuous input** (trackpad, high-resolution wheel, or no `wheelDeltaY`): absorb,
     and stay `skidding` until an event arrives `SKID_GESTURE_IDLE_MS` (250 ms) or more
     after the previous one; that one is forwarded, then `spent`.
5. Record `box`, `dir` and `lastAt`.

"Absorb" means don't forward. Over a box that overflows, it also means don't
`preventDefault()`: `contain` on the box keeps anything from scrolling. Over a box whose
content fits (a `skidWhenFits` tool preview), `contain` has nothing to act on, so the
absorbed notch is cancelled with `preventDefault()`.

### 4.4 What the user feels

With a notched wheel and the pointer still: the pane scrolls, a preview slides under the
pointer, notches scroll the preview to its edge, the next `SKID_NOTCHES` notches are the skid,
and the one after scrolls the pane. The same happens downward. Reversing direction re-arms.

**The edge line (decided: on).** While a box absorbs, the edge it's pinned against shows
a 2 px accent line (`box-shadow: inset`, so nothing moves). It stays on for the whole
skid, one indicator rather than a flash per notch, and starts a 150 ms fade
`SKID_FLASH_MS` (300 ms) after the last absorbed notch. The helper adds `scroll-handoff-box` to
each box (for the transition) and toggles `scroll-handoff-skid--top` /
`scroll-handoff-skid--bottom`. None of the four boxes sets its own `box-shadow` or
`transition`, so nothing is overridden. Reduced motion drops the fade, not the flash.

### 4.5 Unchanged

- Ctrl+wheel zoom, and horizontal scrolling inside a box.
- Pane follow and pin (`AgentDocumentVirtualList`). A skid scrolls nothing; a forwarded
  notch sets `scrollTop` exactly as before. The wheel event still bubbles to the pane, so
  the pane's user-scroll-intent window sees the gesture either way.
- The tool preview's own follow-the-output logic (`ToolOverlayLog.tsx`), which listens for
  the wheel on the box itself.
- Wheel over the pane outside every box: native.

## 5. Edits

1. `components/scroll-handoff.ts`: `nextSkid` (pure), `wheelNotches`, the per-pane state
   and passive pane listener, and the edge line. `attachScrollHandoff(el, opts?)` gains an
   optional `{ skidWhenFits }`; existing calls are unchanged.
2. `ToolOverlayLog.tsx`: passes `{ skidWhenFits: true }` (§8, decision 4).
3. `styles/_document-nodes.scss`: `.scroll-handoff-box` (the transition) and the two
   `.scroll-handoff-skid--*` edge lines.
4. `components/scroll-handoff.test.ts`: the hand-off tests now expect the skid.
5. A pointer to this spec from `SPEC_TOOL_PREVIEW_SCROLL_CHAINING_2026_07_03.md` and
   `SPEC_AGENT_PANE_PREVIEW_CLEANUPS_2026_09_26.md` §2.

`JektBubble.tsx` and `ContextDeliveryCard.tsx` are unchanged; they already call
`attachScrollHandoff`.

## 6. Tests

**Unit, `nextSkid`:** arrival absorbs, then forwards; off the edge is native and re-arms;
a different box or direction is an arrival; a coalesced event forwards the notches beyond
the first; continuous input is absorbed under the idle gap and forwarded after it; a box
that doesn't overflow forwards at once.

**DOM, `attachScrollHandoff`** (stubbed geometry; `wheelDeltaY` and `timeStamp` set on the
event): skid then forward, at the bottom and at the top; a notch that brings the box to its
edge, then the skid; Ctrl+wheel and `deltaY 0` ignored; a box that fits forwards at once by
default, and skids in both directions with `skidWhenFits`; a
coalesced event carrying more notches than the skid; reversal; leaving for the pane and returning; a second box; a trackpad
gesture; the edge flash and its fade; detach.

**Live** (isolated `task dev`): drive real wheel input over a box with CDP
`Input.dispatchMouseEvent` (`mouseWheel`), logging both `scrollTop` values and the event's
`wheelDeltaY`. CDP-injected wheels skip Chromium's own latching, which this design doesn't
rely on. A real mouse and a precision touchpad each still need one manual pass.

## 7. Risks

| Risk | Mitigation |
|---|---|
| A skid at every box edge slows a fast scroll through a long conversation | `SKID_NOTCHES` notches per edge, by design. If it proves too sticky, skip the skid when the previous wheel event was under ~40 ms ago (a fast spin). Not in v1. |
| High-resolution wheels (a fraction of 120 per event) are treated as continuous | They skid until the gesture pauses, like a trackpad, which matches how they feel. Tests pin both classes. |
| A box that grows or shrinks under the pointer (streaming output) flips `atEdge` | Read per event; leaving the edge re-arms, so at worst one more skid. |
| The virtual list replaces a box node mid-gesture | A new node is a different box: an arrival, one skid. Harmless. |
| `wheelDeltaY` is non-standard | Present in Chromium, our only engine; absent means continuous. |

## 8. Decisions (operator, 2026-10-04)

The operator accepted the recommendations:

1. **The edge flash during a skid:** on (§4.4).
2. **Skid length:** a constant (`SKID_NOTCHES`), not a setting, until someone asks for
   one, tuned by trying it: one notch at first, then two (with the edge line kept on for
   the whole skid rather than flashing once per notch), then **three** (2026-10-05).
3. **Scope:** every capped box in the conversation, which on main is the four boxes of §3,
   all through the one helper.
4. **Tool previews without a scrollbar skid too** (2026-10-05, after trying it). A tool
   preview whose content fits still holds the skid, with the edge line, before
   the pane moves (`skidWhenFits`). Jekt and context-delivery boxes that fit keep handing
   notches straight on.

## 9. Amendment, 2026-12-19: gesture-start skid, not preview-arrival skid

### 9.1 The problem

Scrolling a conversation with the wheel and the pointer at rest, the wheel went dead again
and again: a notch, or a whole trackpad swipe, moved nothing. Measured in a dev build of
main, with a conversation of expanded messages and tool calls under a resting pointer: a
short wheel gesture moved nothing in 59 of 62 tries over a preview box (a jekt body, whether
its content fit or overflowed), in either direction, and in 0 of 118 tries over plain rows.

The cause is the skid on arrival. §4.3 rule 1 arms the skid whenever the wheel comes over a
box, and a box is nearly always at an edge in the wheel's direction when it does: a box
whose content fits is at both edges at once (rule 2, since the 2026-10-07 amendment), a box
nobody scrolled sits at its top, and a log that follows its output sits at its bottom. So
every preview that slides under the pointer costs the skid's notches (`agent:previewskidnotches`,
2 by default) before the pane moves again, and on a trackpad the rest of the swipe. In a
conversation full of previews that is a dead spot every few notches.

### 9.2 The rule now

The skid keeps the first case of §1 (scrolling a preview to its edge), adds a skid when a
new gesture starts over a preview at an edge, and gives up the second case (a preview
arriving under the cursor):

1. **A box holds the wheel at its edge if the wheel has scrolled that box since it came
   over it, or if the current wheel gesture began over that box at its edge.** The latter
   applies to a preview whose content fits as well as one already at the top or bottom.
   The state records both `scrolled` and the gesture-start hold.
2. **Scrolled is observed, not assumed.** An event left to the box (rule 3 of §4.3) records
   the box's `scrollTop` (`leftAt`). If the next event over the same box finds it 1 px or
   more away from there, the wheel scrolled it. Two things make "the event was left to the
   box" too weak a sign: the browser gives a wheel sequence to the scroller it started over
   (§2), so an event left to a box that arrived mid-gesture may move the pane and not the
   box; and a log that follows its output moves with no wheel at all, which is why a move
   counts only after an event that was left to the box.
3. **At an edge with neither hold condition, the event is forwarded at once,** with no edge
   line: the wheel is passing over. This covers a preview that slides under the pointer
   during an active gesture, a box whose content fits when the gesture started elsewhere,
   and a log pinned to its bottom.
4. **The gesture-start hold lasts while the wheel stays over that box.** A wheel event over
   another box, or over the pane outside every box, clears the box hold while retaining the
   active-gesture timestamp. A pause starts a new gesture. Turning the wheel round inside
   the box keeps the hold and starts the skid over for the other edge.
5. With `scrolled` true, rule 4 of §4.3 applies unchanged: notched input absorbs the
   setting's notches, continuous input until the gesture pauses, then `spent`.

`skidWhenFits` and `canSkid` remain removed: fitting previews skid only when the gesture
starts over them, not whenever they arrive under a resting pointer. `previewBox()` stays
the one helper every preview box attaches. A box that shrinks to fit after the wheel
scrolled it still cancels its absorbed notches itself (§4.3, "Absorb").

### 9.3 What the user feels

- Scrolling the pane with the pointer at rest: a preview that slides under the pointer
  during the gesture lets the pane carry on, with no dead notch and no edge line.
- Starting a new gesture over a preview at its top or bottom edge, or over a preview whose
  content fits, gives the preview the configured skid before the pane moves.
- Scrolling inside a preview to its end: the skid, as before. The end is felt, and the
  notches meant for the preview do not run on into the pane.
- A preview that has room in the wheel's direction when it arrives still takes the wheel,
  as any nested scroller does. That is §1's second case as it was before the skid, and this
  amendment does not change it.

### 9.4 The setting

`agent:previewskidnotches` keeps its meaning, default (2) and range; 0 still removes the
hold. Its descriptions (schema, settings template, Settings > Advanced) say that a preview
scrolled by the wheel, or one under the pointer when a new gesture starts, holds it.

### 9.5 Tests

**Unit, `nextSkid`:** an edge the wheel scrolled the box to absorbs, then forwards; a new
gesture starting at an edge absorbs, while an edge found after a gesture started elsewhere
forwards at once; an event left to the box counts only if the box moved, by a pixel or more;
a move with no event left to the box does not count; another box starts with no hold, and so
does the first on the way back; turning the wheel round skids again at the other edge;
coalesced and continuous input and the limit as in §6.

**DOM, `attachScrollHandoff`:** the §6 cases, each after a notch that scrolls the box to its
edge; a new gesture starting at an edge or over a fitting box skids before forwarding; a
preview sliding under the pointer during an active gesture forwards at once; a box that
did not move under an event left to it; a log that grows while pinned; a box that grows
from fitting to overflowing forwards until it is scrolled; a box that shrinks to fit after
it was scrolled cancels the absorbed notches; leaving for the pane and returning, and a
second box, forward at once. The hover panel: the same for a tall panel that was scrolled;
a panel that opens at its edge forwards immediately, like the existing panel behavior.

**Live:** as §6. A real mouse still needs one pass, because wheels sent through the
debugging connection skip the browser's own latching, which rule 2 exists for.

### 9.6 Alternatives not taken

- **Hold only in boxes the person opened** (a tool call or message they expanded
  themselves). It needs every preview to know who opened it, and a box the person opened
  but only scrolls past would still go dead.
- **Default the setting to 0.** No dead spots, but the end of a preview is no longer felt
  for anyone who has not found the setting.

## 10. Amendment, 2026-12-19: a new notched gesture re-arms a spent skid

### 10.1 The problem

Once a notched-wheel gesture used up the skid and the pointer stayed over the same preview,
`phase` stayed `spent` for every later gesture in that direction. Each new spin was forwarded
at once with no skid, so scrolling to the bottom of a preview and continuing to scroll gave
no edge resistance again.

### 10.2 The rule now

In `nextSkid`, a notched-wheel event on the same box in the same direction continues the
previous gesture. While `phase` is `skidding`, its `absorbed` count survives a pause until the
limit, so a slow notch-by-notch spin reaches the skid and forwards. A spent notched skid
records `forwarded` (whether it has forwarded at least one notch): until it has, a slow notch
after `SKID_GESTURE_IDLE_MS` forwards and gets past the edge; once it has forwarded, a new
gesture over the preview after that gap re-arms the skid (`absorbed = 0`), so every later spin
feels its edge. A preview that slides under the pointer during an active gesture still forwards
at once (§9), and continuous input keeps its rule from §4.3 (absorbed until the pause, the
event after the pause is forwarded and spent).

### 10.3 Tests

**Unit, `nextSkid`:** a spent notched skid keeps forwarding within one gesture (events closer
than the idle gap); an event `SKID_GESTURE_IDLE_MS` later absorbs the setting's notches again,
then forwards; a pause while still `skidding` keeps the absorbed count until the limit, then
forwards; a slow notch-by-notch spin past a spent skid forwards and gets past the edge, then
the next gesture over the preview skids again; a forwarded upward coalesced notch counts as
forwarded.

**DOM, `attachScrollHandoff`:** after a skid and a forwarded spent notch, a new notched gesture
after the idle gap absorbs the setting's notches and then forwards again; a preview arriving
under the pointer mid-gesture still forwards at once (§9 tests).
