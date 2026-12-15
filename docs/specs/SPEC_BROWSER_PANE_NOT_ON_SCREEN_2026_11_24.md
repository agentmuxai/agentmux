# Spec: a browser pane the agent opened that is not on screen, or too small to use

**Status:** active — approved; phase 1 is built in pieces (Kanban #48269). Read against origin/main `486666bc3b`; nothing here was run.
Phase 1 progress: item 2 (the refusal text) shipped earlier with the hidden-pane answer (#9238). Items 3, 4 and 5 (zero viewport, the
zero-width line on snapshot and find, the `zoom width` floor) are in the first build PR. Item 1 (the `open` answer's `pane` fields) follows
the change that makes `open` answer only for a pane a window drew, because it is built on top of it.
Live behaviour (a background tab, a crowded tab) is window-manager and CEF behaviour: section 7 says what a run has to settle.

## 1. The problem

An agent opens a Browser pane, reads it, and then cannot act in it, or acts and nothing happens, in three cases:

1. **Background tab.** The pane is in a tab the person is not looking at. A click answers `PAGE_HIDDEN`
   (`crates/cef/src/browser_api/click_delivery.rs`: "ask the person to bring the pane into view"). Nobody is looking
   at that tab, so there is no one to ask, and a look-only read has no other way to expand a section or switch a tab.
   (The answer is honest: before #47534 it was "done" for a click that did nothing.)
2. **Crowded tab.** The pane opens in a tab that already holds many panes and gets a viewport of a few dozen CSS
   pixels. Clicks answer "outside the visible area" or "done" with nothing changed, toolbars fold into an overflow
   menu, and a screenshot is a sliver.
3. **Zero width in a background tab.** The page lays out at zero width, so elements report negative or zero
   boxes, while `snapshot` shows the page as if it were fine.

Cost seen: several agents hit it in one evening; one spent about 25 calls and three hand-offs to the person.

## 2. What exists today (from the code)

- `Browser open` places the pane: docked (default: below the agent's own pane, `split` to choose a side) or
  `floating: true` (a window over the app, shown without taking the person's focus, 1040 x 760 flush right unless
  told, at most 4 per agent, and the answer says where it went). It never reports a docked pane's size and never
  limits it: no minimum-size check exists in `crates/mcp`, `crates/srv/src/server/app_api` or
  `crates/cef/src/browser_api`.
- `Pane activate_tab` switches the active tab of the workspace. It works, but it is the person's tab that changes:
  it takes their view, which an agent's `open` is specified never to do.
- `zoom` (`zoom.rs`) emulates a viewport of `pane / factor` CSS pixels. `Ask::Width(w)` gives
  `factor = clamp(pane_w / w, 0.25, 2.0)`, so for a pane much narrower than a quarter of `w` the factor stops at
  0.25 and the page is laid out at `pane_w / 0.25`, not at `w`. The answer's `describe` does print the real viewport,
  but nothing says the asked width was not reached.
- The click path asks the page whether it is shown (`document.visibilityState`, `click_watch.js`) and refuses before
  sending anything when it is not. That is the right refusal; its text is the gap.
- A hidden pane may also be put to sleep by the hibernation policy (it wakes on the next Browser call).

## 3. Requirements

R1. An agent never has to ask the person to bring a pane forward when the agent could have placed it where it is
    seen. Every refusal says what the agent can do itself, in a line.
R2. A pane's size and whether it is on screen are known to the agent from the `open` answer and are never silently
    wrong afterwards.
R3. A click or read that cannot work because the pane has no usable size fails with the reason and the numbers
    (`viewport 0 x 0`), never "done".
R4. `zoom width` either lays the page out at the asked width or says it did not and what it got.
R5. An agent's `open` still never takes the person's tab, focus or caret.
R6. Nothing changes for a pane that is on screen and large enough, apart from the extra fields in answers.

## 4. Options considered

| Option | What it is | Verdict |
|---|---|---|
| A. Bring the tab forward | `Pane activate_tab` before acting | Rejected as the way out: it takes the person's view (R5). It stays available as an explicit, separate agent action. |
| B. Open floating | `Browser open floating: true` already puts the pane over the app without taking focus | Adopt as the answer to "no one to ask": the refusal and the `open` answer point to it. At most 4 per agent stays. |
| C. Keep a real viewport for a hidden page | Host keeps the page "shown" (or lets it lay out at its last real size) while an agent action is in flight | Possible, not known: CEF hides a page in a background tab, and input to a hidden page is what is refused today. Needs the run in section 7 before any design. Not in phase 1. |
| D. A tab of its own | An agent-opened pane goes into a tab it creates and brings forward | Rejected for the same reason as A (a new tab is switched to). |

## 5. Design

### Phase 1: say the truth, and give a way out (no CEF behaviour change)

1. **`Browser open` answer** gains `viewport: { width, height, shown }` in CSS pixels, measured after placement, and
   `shown: false` when the tab is not the active one of its window. The answer's `pane` key is already the pane's
   id, so the size lives under `viewport`. When the pane is smaller than 400 x 300, or not shown, the answer adds
   a `size_warning` line: "this pane is N x M and not on screen: open with floating: true to get a pane that is
   shown without taking the person's focus". A floating open already reports `placed`.
2. **Refusal text.** `PAGE_HIDDEN` becomes: "this pane is in a tab that is not on screen, so it takes no clicks:
   nothing was clicked. Close it and open it again with floating: true (shown without taking the person's focus),
   or ask the person to bring the tab forward." The first half is something the agent can do now.
3. **Zero or tiny size.** Before sending a click, if the page's viewport is under 1 x 1 (the page reports
   `innerWidth` or `innerHeight` of 0) the click fails with "this pane is not on screen (viewport 0 x 0)", the same
   fix line. A click on an element whose box is zero-sized fails with its own words ("the element has no size on
   the page") instead of "done".
4. **`snapshot` and `find` on a zero-width layout** carry the same one line at the top ("the page is laid out at
   0 x N: its boxes are not real"), so a read does not look fine.
5. **`zoom width`.** The factor floor for `Width` is lowered (`clamp_factor` keeps 0.25 for `Factor` and `Fit`, which
   are for people looking) so a narrow pane can lay a page out at the asked width, drawn small. If the asked width
   still cannot be reached (below a floor of 0.05, or a zero-size pane) the answer says "asked 1280, got 224:
   the pane is too small" in place of the plain description. The 320 to 3840 range check stays.

### Phase 2: a click that works in a background tab (only if the run says it can)

Option C, if the run in section 7 shows CEF can lay out and deliver input to a page that is not on screen without
taking focus, behind the same answer fields as phase 1. If it cannot, phase 1 is the whole feature and the
refusal stays honest.

## 6. How each case is tested (one realistic page each, no site names)

Page fixtures are served by the test harness: a page with collapsed sections (accordion), a tab widget, and a
toolbar whose buttons fold into an overflow menu below a width.

| Case | Test |
|---|---|
| Open reports size and shown | Unit: the answer builder given a pane of 1000 x 700 shown, 50 x 40 shown, 800 x 600 not shown: the fields and the warning line. |
| Hidden page refuses with the way out | Unit: `begin` on a page reporting hidden returns the new text, which contains `floating: true`; the existing "nothing is sent" assertion stays. |
| Zero viewport | Unit: a page script result of `innerWidth: 0` makes the click fail with the viewport numbers; a zero-size element makes it fail by its own text. |
| `zoom width` | Unit on `zoom::plan`: pane 56 x 56, `Width(1280)` gives the layout width asked or the "asked, got" text; panes of ordinary size keep today's plan exactly. |
| Floating is the way out | Harness run (testbed): open floating while the agent's own tab is in the background; the accordion fixture is expanded by a click and read back; the person's active tab did not change. |
| Crowded tab | Harness run: a tab with 8 panes, `open`, answer reports the small size and the warning; the same click after a floating reopen works. |
| Background layout | Harness run: the page in a background tab reports its layout width; the refusal and the snapshot line appear. |

Unit tests run in CI; the harness runs are labs on a testbed host (section 7).

## 7. What a run has to settle (before phase 2, and to confirm phase 1)

On a testbed host with a real window, built from current main, one fixture page each:
1. In a background tab: the page's `visibilityState`, its layout width, whether a click sent through the input
   route arrives (today: no), and whether anything keeps a page laid out and clickable without showing the tab.
2. In a tab of 8 or more panes: the pane's size as `open` would report it; and whether the reported 56 x 56
   viewport after `zoom width: 1280` reproduces (by the code above a 56-wide pane should give a 224-wide layout,
   not 56: the report and the code disagree and the run says which is right).
3. Whether a floating pane opened from a background tab is shown and takes clicks without changing the active tab.

## 8. Risks and limits

- Floating panes are capped at 4 per agent; an agent that opens many looks keeps hitting the cap; the build checks the cap's own answer says what to close.
- A floating pane over the app is visible to the person when it opens. That is the point of "shown", and it is how
  agents already show things; it stays off by default.
- Lowering the `zoom width` floor makes text unreadably small in a screenshot of a sliver: the answer says so; the
  fix for a screenshot is a larger pane, which only a person or a floating open gives.

## 9. Out of scope

Changing which tab a docked `open` lands in; any change to how a person's own tab or focus is handled; panes opened
by the person.
