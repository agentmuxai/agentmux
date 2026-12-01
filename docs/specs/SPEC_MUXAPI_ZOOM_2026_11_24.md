# Spec: MuxAPI zoom: an agent reads and sets pane and chrome zoom by value, fits a pane to its content, checks what is cut off, and does the same on another AgentMux instance

**Status:** active - approved by the operator, decisions D1 to D6 taken at the recommendations. Part 1 (the `Zoom` tool with get, set, reset and undo for a pane and the chrome in the caller's own tab and window) is PR #8658 (follow-ups #8661 and #8678). Fit and check (part 2) are PR #8665, with the clipping fixes in #8687; browser panes (part 3) are PR #8668, with the window-prompt guard in #8696; another instance (`host`, part 4) is PR #8712. Built. Left: a check of `host` between two real instances on a testbed host, and the user docs.
**Author:** Jory@narko, 2026-11-24. Read against `origin/main` `a7648060`. Re-checked 2026-11-30 against `origin/main` `c44f17fb`: the zoom code (`store/zoom.ts`, `chrome-zoom.ts`, `zoom-factor.ts`), `set_zoom_factor` and `window:zoom` are as described in section 2; since then others have added a `Pane layout` action and background browser sessions (#48508, #48772), which the layout seam in section 9 should now name as built, not planned. The build re-reads section 2 against its own base.
**Related:** `SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md` (pinned panes), the layout spec #48591 (pane rectangles), presentation mode #48589, recording #48593, demo seed #30225 (seams only, section 9).

## 1. What this is, in one paragraph

An agent that records a tutorial, or checks how a screen looks, needs the screen to show everything the viewer must read. Today it can only press zoom keys on its own pane. This spec adds one small MuxAPI tool, `Zoom`, with six actions: **get** (read zoom as numbers, with range and step), **set** (by value, for a pane or the window's chrome), **fit** (the largest zoom at which a pane's content is not cut off), **check** (a read-only list of text that is cut off and columns or rows out of view, each with its label, using the same measure as fit), **reset** and **undo**. Every action also works on another AgentMux instance the caller is trusted by, under the same rules the other tools' `host` parameter already follows. A change is shown to the person with who made it and an Undo, never takes focus, and is recorded as the agent.

## 2. Where things are today (read in code, `origin/main` `a7648060`)

Each of these was confirmed in the code; the numbers are the ones the build must keep.

- **Pane zoom is a block meta number, `term:zoom`** (`frontend/app/store/zoom-factor.ts`): range 0.5 to 2.0, written rounded to 0.01; absent means 1.0. A pane's parts can use their own key (`zoom-parts.ts`). A PDF view has its own range (up to 15, ratio steps, `pdf-zoom.ts`). Only views with the `paneZoom` capability take part (`zoom.ts` `getBlockZoom`); the browser view does not have it. Steps by the person: key 0.1, wheel 0.05 per notch (`store/zoom.ts`). Writes go through `setBlockZoom`, which holds the new level locally for 1.5 s (`pane-zoom-local.ts`) so a burst of wheel events does not step from a stale value. srv mirrors an agent pane's `term:zoom` to the agent content's `ui:zoom` (`object_helpers.rs`), which also seeds new agent panes.
- **Chrome zoom is window state in the frontend only**: it sets the CSS variable `--zoomfactor` on the root (`store/zoom.ts` `applyChromeZoomCSS`) and is kept in `sessionStorage` (`agentmux:chrome-zoom`), so a reload keeps it and an app restart starts at 1.0. Range 0.5 to 2.0, wheel step 0.05. Only Ctrl+wheel over the chrome sets it: no key, no command, no reset. Panels follow it.
- **Three things that look like chrome zoom and are not used:** the host command `set_zoom_factor` (`crates/cef/src/commands/window/meta.rs`, clamp 0.5 to 3.0) is defined in `cef-api.ts` but never called, and its stored value stays 1.0; the setting `window:zoom` is declared in `schema/settings.json` and `wconfig/types.rs` and has no reader. The build must not build on them.
- **The existing agent commands are `view:zoom:in`, `view:zoom:out`, `view:zoom:reset` and `view:zoom:resetAll`**, run by `UI command` (`ui.rs`, `ui_shortcuts.rs`, `ui_handlers.rs` `resolve_target`: the caller's own pane or a browser pane it drives). They step, they cannot take a value, and they **focus the target first** (`keybindings/app-api.ts` `runCommand`). Their answer says "Ran ..." whatever happened (`keymodel.ts`'s `run` always returns true): on a view with no `paneZoom` capability, including a browser pane, nothing zooms and the answer still says it ran.
- **No MuxAPI read of pane or chrome zoom exists.** srv can read `term:zoom` and `ui:zoom` from block meta, but no tool exposes them. Chrome zoom and the pane's held level are only in the window.
- **Browser panes have two mechanisms, neither readable by the Zoom tool today.** The person's Ctrl+wheel steps Chromium's per-site zoom level (`browser_panes/zoom.rs`, 0.05 steps, 0.5 to 2.0, Windows only, no read route). The agent's `Browser zoom` (`browser_api/zoom.rs`, MCP `browser_zoom.rs`) is device-metrics emulation by CDP: range 0.25 to 2.0, by factor, by width (320 to 3840 CSS px), fit, reset and status; its fit reads `document.documentElement.scrollWidth`.
- **There is no content-width measure to reuse for panes.** `width-fit.ts` `contentWidth` is private and measures header parts; `header-fit-measure.ts` `headerOverrunPx` measures the header. The only fit logic for content is the Browser tool's, host side, for a page.
- **`host` routing already exists for other tools**: `Tasks`, `Agents`, `Identity` and `Google` take `host` (`tool_schemas.rs`; `remote_op.rs`; srv `remote_ops/send.rs` resolves `name[/channel[/install]]` among LAN instances and posts signed to the peer's `/agentmux/remote/op`). The receiving side (`remote_ops/receive.rs`) checks, in order: LAN key only, remote ops not switched off, the shape of the params, audience, clock skew, the caller's pinned key, the signature, the certificate, install trust (for writes and personal reads), and a nonce. A new op is one arm in `remote_ops/mod.rs` `lookup` with a class (`read`, `read_personal` or `write`). `Verification::Wan` exists in the code and nothing uses it: **there is no relay path for remote ops today.** `UI` and `Pane` do not take `host`.
- **The nearest precedent for showing an agent's change** is `store/keybinding-agent-edit.ts`: a notice "<agent> changed N shortcuts" with Show and Undo for 60 s, and Undo restores the old value only when the person has not changed it since. Zoom has none of this: only a transient percent indicator, no actor, no notice, no undo.

## 3. Requirements

1. **Read.** The zoom of any pane in the caller's tab (by block id) and of the window's chrome, as numbers, each with `min`, `max`, `step` and the default.
2. **Set by value.** A pane's zoom (any pane in the caller's own tab, and a browser pane the caller opened) and the chrome zoom of the caller's own window. Refused cases are named in section 8 with what works instead.
3. **Fit.** Set a pane's zoom to the largest value at which its content is not cut off (section 5), with a floor below which it refuses and says the pane is too narrow.
4. **Check.** A read-only report, with the same measure, of which text is cut off and which columns or rows are out of view, each with a label, so a recorder or a look check can refuse to go on while something the viewer must read is cut (section 6).
5. **Across instances.** The same read, set, fit and check on another instance: another channel on the same host, a LAN peer, and through the relay, under the existing trust rules (section 8).
6. **The person's protections.** A change is visible (who, what, from which machine), never takes focus, is undone in one step, and is recorded as the agent, never as the person. No "operator only" gate: confinement is by tab, window and trust.
7. **Container agents** get everything: nothing here writes on the host (a block's meta, and a window's own state).
8. **Out of scope, named only:** arranging a tab's layout (#48591), window size, a presentation mode (#48589), whole-window recording (#48593), the demo seed (#30225).

## 4. Design

### 4.1 One small tool: `Zoom`

A new MuxAPI tool, not more actions on `UI`: `UI` has no `host`, and the cross-instance part needs one. Six actions: `get`, `set`, `fit`, `check`, `reset`, `undo`. Every action accepts `host` (omitted: this instance). The tool is declared in `crates/mcp/src/tool_schemas.rs` and wired in `tools/mod.rs` as the other families are; srv routes are `POST /api/v1/ui/zoom/<action>`, audience `Everyone` (as the Browser zoom route).

Alternative considered: actions `zoom_*` on `UI`. It saves one tool in every agent's list and costs a `host` parameter on a tool that has none and a second meaning for `UI`'s target rules. Recommended: the new tool (decision D1).

### 4.2 Who owns which value

- **Pane zoom** is written by srv to the block's meta (`term:zoom`, the key the person's wheel writes), so it is persisted, synced to every client of the window, and the one source of truth. Absent means 1.0; `reset` deletes the key, exactly as `zoomReset` does. The agent-content mirror (`ui:zoom`) follows by the existing path. The window picks the value up as it does for the person's own change, so the pane's zoom does not need the window to be reachable to be set (a pane in a hidden tab can be set; it cannot be measured).
- **Chrome zoom** is window state, so a window must carry it out: srv sends it to the window that holds the caller's pane through the same path `UI command` uses (srv `proxy_data` to the host, then the window's bridge), on a new host route `/agentmux/zoom/<op>` that calls `window.__agentmux_zoom.<op>` in that window. The window calls the existing `setChromeZoom` (so the 1.5-s hold, the clamp and the `sessionStorage` copy are unchanged).
- **Browser panes** keep their one agent mechanism: `Zoom` on a browser pane the caller drives delegates to `Browser zoom` (device-metrics emulation) and answers in the same shape with `mechanism: "emulation"` and that tool's range (0.25 to 2.0). The person's Chromium page zoom (Windows only, unreadable today) is not read or set by `Zoom`; `get` for a browser pane says `mechanism: "emulation"` so no one assumes it is.

### 4.3 Numbers

- Values are factors, 1.0 = 100%. A value is rounded to 0.01 (the stored precision); the answer shows what was stored.
- `min`, `max` and `step` come with every read, per target: panes 0.5 to 2.0 (a PDF pane reports its own), chrome 0.5 to 2.0, browser emulation 0.25 to 2.0. `step` is the person's step (0.1 key, 0.05 wheel) for information; an agent's value may be any multiple of 0.01.
- **A value out of range is refused, not clamped** (`out_of_range`, with `min` and `max`), so a script never believes it set 0.3 when it got 0.5.

### 4.4 Request and answer shapes

All answers carry `ok`. Errors are `{ok:false, error, message, ...}` (section 10).

**`Zoom get`** — `{action:"get", scope?: "tab" (default) | "pane" | "window", block?, host?}`

```json
{ "ok": true,
  "window": { "label": "window-1", "chrome": { "value": 0.9, "min": 0.5, "max": 2.0, "step": 0.05, "default": 1.0 } },
  "tab": { "id": "…", "visible": true },
  "panes": [ { "block": "…", "view": "kanban", "title": "Kanban", "supported": true, "visible": true, "minimized": false,
               "zoom": { "value": 0.83, "min": 0.5, "max": 2.0, "step": 0.1, "default": 1.0, "mechanism": "css" } } ] }
```

`scope:"pane"` returns one entry; `"window"` the `window` part only. A pane whose view has no `paneZoom` capability shows `supported:false` and no `zoom`. A remote `get` is a personal read (section 8.2) and its answer carries the `window` and `tab` every remote write must send back.

**`Zoom set`** — `{action:"set", target:"pane"|"chrome", block? (pane), value, host?}`

```json
{ "ok": true, "target": "pane", "block": "…", "before": 1.0, "after": 0.83, "undo_token": "zoom-7f3a…", "shown": true }
```

**`Zoom reset`** — `{action:"reset", target:"pane"|"chrome"|"all", block?, host?}`: the same answer with `after: 1.0`; `all` resets every pane in the caller's tab (the `view:zoom:resetAll` meaning) and, with `chrome:true`, the chrome too. One `undo_token`.

**`Zoom fit`** — `{action:"fit", block | blocks:[…] | "all" (every supported pane in the caller's tab), max?, min_text_px?, axis?, apply?: true, host?}`

```json
{ "ok": true,
  "results": [ { "block": "…", "view": "kanban", "before": 1.0, "after": 0.83, "fits": true, "applied": true,
                 "smallest_text": { "label": "In review", "css_px": 10, "effective_px": 8.3 } } ],
  "refused": [ { "block": "…", "error": "too_narrow", "floor": 0.5, "limiting": { "label": "Backlog", "kind": "column", "hidden_px": 41 } } ],
  "undo_token": "zoom-91c0…" }
```

`ok` is true when every named pane fits. `apply:false` measures and returns what it would set and changes nothing (no notice, no token).

**`Zoom check`** — `{action:"check", block | "all", axis?: "x" (default) | "y" | "both", min_text_px?, host?}`

```json
{ "ok": false,
  "panes": [ { "block": "…", "view": "kanban", "zoom": 0.89, "chrome": 0.9, "fits": false,
      "clipped": [ { "label": "Spec: MuxAPI zoom: an agent reads and sets pane…", "kind": "ellipsis", "visible_px": 210, "needed_px": 342 } ],
      "out_of_view": [ { "label": "Done", "kind": "column", "axis": "x", "hidden_px": 118, "hidden_fraction": 0.62 } ],
      "smallest_text": { "label": "In review", "css_px": 10, "effective_px": 8.9, "below_floor": false } } ] }
```

`ok` is true only when no pane has anything clipped or out of view and no pane's smallest text is below the floor.

**`Zoom undo`** — `{action:"undo", undo_token, host?}`: restores each value the token changed, unless the person changed that target since (then that one is left and named: `{restored:[…], left:[{target, reason:"changed_since"}]}`). A token lives 60 s, as the notice does; one token covers one call (a fit over `"all"` is one step).

### 4.5 What the build adds to the views

A scroller that is scrolling by design (a terminal's scrollback, the agent transcript, an editor) would be reported "out of view" by every check. A view marks it `data-fit-ignore` on the scroller; the check and fit skip it and everything inside it. The build lists the views and marks them (terminal, agent transcript, editor, browser view, log views); a view with no mark and a sideways scroller is treated as content that must fit. Views whose content reflows to the width (a terminal's columns follow the width) report `fits:true` at any zoom and `fit` leaves them as they are.

## 5. The fit measure

**What "fits" means.** At a zoom `z`, in the pane's body, for the axes asked (default sideways only):

1. no scroller that is not `data-fit-ignore` has content wider than itself (`scrollWidth > clientWidth`, counting the sub-pixel: more than 1 px);
2. no element with `text-overflow: ellipsis` or `overflow: hidden` that holds text is cut (`scrollWidth > clientWidth` on that element), for a text the viewer must read: an element with `aria-hidden`, or `data-fit-ignore`, or no text, is skipped;
3. every child of a sideways scroller is inside its visible box (that is what 1 means for a column: nothing to scroll to);
4. the smallest text is not below the floor (below).

**The floor.** `min_text_px` (default 8) is the smallest effective text size, in CSS pixels as the viewer sees them, that fit may produce. The effective size of a text is its computed `font-size` times the scale that zoom and chrome zoom give it, read from the laid-out box (`getBoundingClientRect` over `offsetWidth`) so the build measures what the page shows and not what it assumes about which wrapper carries the zoom. Fit refuses when reaching 1 to 3 would need text below the floor, and says what limits it (`too_narrow`, the zoom floor reached, and the element that still does not fit). The zoom floor is also the target's `min` (0.5).

**The search.** Fit tries zooms from the ceiling down: `max` (default **the pane's current zoom**, so fit never enlarges a pane and never undoes a person's own zoom-out; pass `max` to allow it) in steps of 0.01 to the floor. Because less zoom gives content more room, the predicate is nearly monotonic, so the search is a binary search on the integer hundredths, followed by a short linear confirm: the answer is the largest value at which the check is clean and the next 0.01 up is not (this settles the case where a minimum width makes it non-monotonic). About 6 measurements.

**No flicker.** Each measurement sets the zoom, forces layout and reads, in one synchronous task, so the browser paints none of the values it tried: a recording shows one change, from before to after. The final value is applied the usual way (block meta). The measure runs in the window that shows the pane, which is why fit and check need the pane to be laid out (section 10, `tab_not_visible`, `pane_minimized`).

**Order with the chrome zoom.** Panels and the layout follow the chrome zoom, so it changes every pane's width. The order for a screen is: set the chrome zoom, then fit the panes, then `check`. `Zoom set` of the chrome answers with the panes whose check result changed (`panes_changed: [block…]`) so a script knows what to re-fit. Fit and check measure at the chrome zoom they find.

**A worked case** (the acceptance example): a Kanban pane at chrome zoom 0.90 scrolls sideways at pane zoom 0.89 and shows every column at 0.83, with its smallest text a little over 8 px. `check` at 0.89 lists the columns out of view with their labels; `fit` with default arguments sets 0.83 (within 0.02 on another window size) and the next `check` is `ok:true`.

## 6. The check, in one sentence each

- **Labels never carry hidden text.** A label is taken only from text that is on screen in the clear. Nothing comes from a password or other secret field, the Vault view, a masked value, a sensitive-message card that has not been opened, or anything the screenshot redaction blacks out: the check uses the same set as `screenshot_redact.rs`, one list and not a second copy, and those elements carry `data-fit-ignore` by default. A clipped secret field may be reported as clipped, with the label `hidden field` and no text. Test: a clipped secret field is reported without its text.
- **`clipped`**: text the viewer can read only in part: the element's label (its accessible name, else its visible text cut to 60 characters, else `<tag> in <view>`), `kind` `ellipsis` or `clipped`, the pixels shown and the pixels it needs.
- **`out_of_view`**: a column, row or tab strip entry outside the visible box of its scroller: the label (a column's heading, else its accessible name), `kind` (`column`, `row`, `tab`), the axis, how much is hidden (`hidden_px`, `hidden_fraction`). Sideways by default, because a list or a terminal is expected to scroll down; `axis:"y"` or `"both"` adds rows beyond the bottom of a vertical scroller that is not marked `data-fit-ignore`.
- **`smallest_text`**: the smallest effective text in the pane, its label, and whether it is under the floor.

The check is read-only: it changes no zoom, and it measures at the pane's current zoom. Fit and check share one measuring function, so a pane that `fit` calls clean is clean for `check`, by construction (a test, section 11).

## 7. The person's protections

- **Visible.** A change shows a notice in the window the pane is in, by the pattern of `keybinding-agent-edit.ts`: "<agent> set Kanban zoom 100% to 83%", with Undo and Show, for 60 s. For a call from another instance the notice says which: "<agent> on <host>". A fit over several panes is one notice naming the count. A read (`get`, `check`) shows nothing.
- **Never takes focus.** `set`, `fit`, `reset` and `undo` do not focus any pane, window or tab (unlike `view:zoom:*`, which focuses its target first). Setting the zoom of a pane that is not in front does not bring it forward.
- **Undone in one step.** Each change answers with an `undo_token`; the notice's Undo does the same. Undo restores only what the person has not changed since, so it never overwrites their own zoom.
- **Recorded as the agent.** The notice and the srv event carry the agent's name and instance (the Browser zoom's `Zoomed{agent}` precedent); the block meta write is made as the agent, and the call is in the agent's tool-call audit row. Nothing is recorded as the person. The name shown and recorded is the **proven identity**: the agent name comes from srv's own record of the authenticated agent, as length-limited plain text, and for a remote call the host part is the pinned peer's name from the verified key. Neither comes from a string in the request, in the notice or in the audit row.
- **`undo_token` is random, single use and bound to its caller.** It is unguessable, accepted once, and only from the caller (the agent and instance; remote: the verified key) that the change was made for; any other caller presenting it gets `not_found`. The notice's Undo is the person's own path and needs no token. Test: another agent presenting the token is refused; a used token is refused.
- **No "operator only" gate.** What an agent may change is confined by tab, window and trust (section 8), not by a rule that needs the person's word.

## 8. Scope and the other instances

### 8.1 On this instance

- **Own tab only.** The caller may read, set, fit and check any pane in the tab that holds its own pane, and the chrome of its own window. A pinned pane (#48543) is shown in every tab, so it counts as in the caller's tab while it is shown there.
- **Scope comes from the caller's proven identity.** The route is open to every agent, so "own tab" and "own window" are derived by srv from the authenticated agent token (and, for a remote call, the verified caller key): the pane that agent is in. Nothing in the request can name "my pane": a block id in the request is a target to be checked against that scope, never a claim of who the caller is. Test: a caller that names a block of another tab as its own is refused `not_in_your_tab`.
- **Another tab** is refused: `not_in_your_tab`. What works: have the pane opened or moved into your tab, or ask an agent that is in that tab (a person's tab is theirs to arrange).
- **Another window** is refused for the chrome and for panes: `not_in_your_window`. What works: an agent running in that window, or the person.
- **A floating pane** is its own window with its own chrome zoom: an agent in a floater sets that floater's chrome zoom, not the main window's.
- **No write while something waits for the person.** `set`, `fit` and `reset` (pane and chrome, local and remote) are refused with `person_prompt_showing` while the target window shows an approval, confirm, sign-in, allow or sensitive-message panel, or while the target pane has been handed to the person (a hand-off, an approval or a question). What works instead: try again when the panel is closed; the refusal says which kind of panel is showing. Those panels also keep an effective text size at or above the floor (section 5) whatever zoom is set. Test: with each kind of panel showing, a write is refused; with the chrome zoom at its minimum, the panel's smallest text is not below the floor.
- **Writes are rate-limited per caller**: at most 30 a minute for a local agent and 10 a minute for a remote caller (the build may tune the numbers; they are constants with a test). Over the limit: `rate_limited` with `retry_after_ms`. Repeated changes from one caller inside the 60-s notice window coalesce into one notice that shows the latest value.
- **A pane whose view does not support pane zoom** is refused: `unsupported_view`, naming the views that do. A browser pane the caller drives goes through the emulation path (4.2); a browser pane it does not drive is `not_in_your_tab` or `unsupported_view` as the rules above give.

### 8.2 On another instance

One path for another channel on the same host and for a LAN peer: srv `remote_ops` (`host` = `name[/channel[/install]]`, as `Tasks` and `Agents` take it); the receiving instance runs the checks listed in section 2 and then the op.

| Action | Class | What it needs on the receiving side |
|---|---|---|
| `get` | `read_personal` | a pinned caller key plus a certified, trusted install: it returns which panes the person has open (block ids, view types) and their zoom |
| `check` | `read_personal` | the same: it returns text taken from the person's screen (labels) |
| `set`, `fit`, `reset`, `undo` | `write` | a pinned key, a certified and trusted install |

`get` is not a plain `read` because the plain reads today (`app.version`, `app.activity`, `app.health`) reveal less than which panes are open on a person's screen. A pinned but untrusted install gets only what those reveal.

- **Which pane a remote call means.** The caller has no pane there, so there is no "own tab". A remote `get` addresses the receiving instance's **window the person last used and that window's showing tab**, and names them in the answer (`window`, `tab`). **Every remote `set`, `fit`, `reset` and `check` must carry the `window` and `tab` from a prior remote `get`** (required, not optional): the receiver refuses a call without them (`window_and_tab_required`), and refuses with `tab_changed` when they are no longer the ones showing, so there is never a write to "whatever is in front" and a script never zooms a tab the person has just moved to. Block ids come from a remote `get`.
- **The relay tier.** Not available: remote ops have no relay path in the code today (`Verification::Wan` exists and nothing uses it), so a call through the relay is refused `not_reachable`, as for every other remote op. When remote ops gain a relay path the zoom ops need no change, since they are one more arm of `lookup`.
- **The person at that machine** sees the same notice, naming `<agent>@<caller host>` (the host part is the pinned peer's name from its verified key, never text from the request), with Undo, and can switch remote ops off (the existing setting), which refuses these calls like all others (`remote_ops_off`). The receiving instance records the call as the remote agent, with its verified identity.
- **What is refused** on a remote call, beyond the trust checks: any value out of range; a block that is not in the showing tab; a call whose window or tab is no longer showing.

### 8.3 Container agents

All six actions are allowed: they write block meta and window state in srv and the window, and nothing on the host's files or processes.

## 9. Seams with the sibling specs (names only; each is designed in its own spec)

- **Layout (#48591, Camper):** the pane rectangles are the layout spec's. After an apply it answers `panes[].rect {x,y,w,h}` in CSS px, with the window's inner size, `pinned: true` on pinned panes, and the tab area's own rectangle. `fit` and `check` read the laid-out pane, so they do not depend on those rectangles; a recorder reads them to know a pane's size and uses this spec to make its content fit. A layout apply never sets a zoom (this spec's), never moves a pinned pane, and answers one `undo_token` for its own undo; this tool's tokens are `zoom-…` and `Zoom undo` takes no other kind.
- **Presentation mode (#48589):** a bundle of chrome zoom and pane zooms is this tool's calls, not a private path, so it needs no new write route.
- **Recording (#48593):** `Zoom check` is the gate: a recorder refuses to start, or stops, while it says `ok:false`.
- **Demo seed (#30225):** independent. It decides what is on the screen; this tool makes what is on the screen readable.
- **Pin (#48543):** a pinned pane is zoomed by its block id like any pane; nothing else is shared.

## 10. Errors

Each is `{ok:false, error, message}` with the fields listed; the message says what works instead.

| `error` | When | Extra fields |
|---|---|---|
| `not_found` | block id unknown | |
| `not_in_your_tab` / `not_in_your_window` | scope rules, 8.1 | `tab`, `window` |
| `unsupported_view` | the view has no pane zoom | `view`, `views` that do |
| `out_of_range` | value outside min..max | `min`, `max` |
| `too_narrow` | fit cannot reach a clean pane above the floor | `floor`, `limiting` |
| `tab_not_visible` / `pane_minimized` | fit or check needs a laid-out pane | what to do: bring the tab forward (a person's action; the tool never does), or restore the pane |
| `changed_since` | undo, the person changed that target | in `left` |
| `undo_expired` | token older than 60 s | |
| `person_prompt_showing` | a write while an approval, confirm, sign-in, allow or sensitive-message panel shows, or the pane is handed to the person (8.1) | `kind` of panel |
| `rate_limited` | writes over the per-caller limit (8.1) | `retry_after_ms` |
| `remote_untrusted` / `remote_ops_off` / `not_reachable` / `tab_changed` / `window_and_tab_required` | 8.2 | |

## 11. Tests

- **Unit, Rust:** the range and rounding rules (`out_of_range` for 0.49 and 2.01, 0.835 stored as 0.84 by the same rule as the person's write); scope resolution (own tab, other tab, other window, floater, pinned pane); each action's class in `lookup` and the refusal order in `receive`; the `tool_schemas` and `ACTS` agreement test for the new tool; the delegation of a browser pane to `Browser zoom`; the seven rules of 8.1, 8.2 and section 7 each have a test: scope from the proven identity (a caller naming another tab's block as its own is refused), `person_prompt_showing` for each kind of panel and the floor under the smallest chrome zoom, remote writes without `window` and `tab` refused, a token presented by another caller or twice refused, the notice and audit name from the proven identity and not the request, a clipped secret field reported without its text, the rate limit and the coalesced notice.
- **Unit, frontend (vitest):** the fit search as a pure function over an injected measure (monotonic, non-monotonic, floor reached, ceiling equal to floor); label derivation (accessible name, text cut at 60, fallback); the one function that fit and check share returns the same verdict for the same input; `data-fit-ignore` skipping; the notice text and Undo restoring only an unchanged value.
- **Real window** (a layout engine is needed, jsdom has none): on **macOS and Linux** as any visual change needs, and on Windows: a Kanban pane at chrome 0.90 — `check` at 0.89 names the hidden columns, `fit` lands within 0.02 of the pane's own measured fit and the next `check` is clean; no frame of a recording shows a tried value; the notice appears with the agent's name and Undo restores; the pane does not take focus; a floater; a remote call between two instances on one host for `get`, `set` and `undo`, and one refused for an untrusted install.
- **Look check** on macOS and Linux of the notice.

## 12. Places the build must touch

- `crates/mcp/src/tool_schemas.rs`, `crates/mcp/src/tools/mod.rs` (`FAMILIES`), a new `tools/zoom.rs` (+ `remote_op.rs` for `host`).
- srv: new `server/zoom.rs` and its routes (`routes.rs`, `http_action_routes.rs`, `route_audience.rs`); `remote_ops/mod.rs` `lookup` and a new `remote_ops/zoom_ops.rs` (pattern: `agent_ops.rs`); the `Zoomed` event and the notice event.
- cef host: a route `/agentmux/zoom/<op>` next to `browser_api/shortcuts.rs`, to `window.__agentmux_zoom`.
- Frontend: `frontend/app/store/zoom.ts` (an exported setter for the chrome and the held level), a new `store/zoom-fit.ts` (the shared measure, the search, the check) and `store/zoom-agent-notice.ts` (from `keybinding-agent-edit.ts`), the `data-fit-ignore` marks in the views of 4.5, `frontend/app/i18n/locales/en.json`.
- Docs: the `Zoom` tool's page in `agentmux-docs` (its own PR there).

## 13. Decisions for the operator

- **D1. A new `Zoom` tool, or `UI` actions?** Recommended: the new tool (it needs `host`, which `UI` lacks).
- **D2. Fit never enlarges**: its ceiling is the pane's current zoom unless `max` is passed. Recommended; the alternative resets a pane the person zoomed out.
- **D3. The text floor**: 8 CSS px effective, overridable per call. Recommended.
- **D4. The relay tier is refused until remote ops have a relay path.** Recommended; building a relay path for remote ops is a separate piece of work that touches trust between machines and goes to AgentY first.
- **D5. `get` and `check` on another instance are both personal reads** (a trusted install is needed: they return which panes are open and text from the person's screen), and every remote write names the `window` and `tab` it read. Recommended.
- **D6. Sideways out-of-view only by default; rows when asked.** Recommended.

## 14. Out of scope

Arranging a tab's layout and named layouts (#48591), window size, a presentation mode (#48589), recording (#48593), the demo seed (#30225); the person's own Chromium page zoom on a browser pane (no read route, Windows only); removing the unused `set_zoom_factor` and `window:zoom` (a clean-up for later); the mobile app's zoom.

---
Agent: Jory@narko
