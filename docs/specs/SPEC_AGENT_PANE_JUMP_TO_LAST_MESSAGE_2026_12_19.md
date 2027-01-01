# Spec: jump between the person's messages in an agent pane

**Status:** active — approved; implementation in PR #10736, awaiting look checks and merge.
**Area:** agent pane
**Date:** 2026-12-19.
**Scope:** frontend agent pane, one small PR: a changeset, a look check on macOS and Linux, and auto-merge.
**Read on:** `origin/main` at `8c63178991` (2026-12-19).

## 1. What is required

A long agent conversation makes it hard to get back to a question the person asked earlier. They ask
something, other messages arrive, they look away, and when they come back the answer is below the fold and
their question is far above. Scrolling until their own message is at the top takes several gestures and is
easy to overshoot.

The pane needs one action — a small control in the pane and an **Up/Down key pair** — that moves through
the person's own messages:

- **Up** goes back through the person's earlier messages, landing each one at the top of the transcript
  with the agent's answer below it. From the bottom, the first Up goes to the person's newest message.
- **Down** goes forward through those messages, and after the newest one ends at the bottom of the
  transcript (following the tail again).
- It must respond at once (no animation, spinner, modal or visible wait);
- it must not move focus out of the composer or another text field;
- it must work in a narrow pane and follow the pane's zoom;
- it must work from the transcript and from the message input where the key does not belong to text editing;
- it must have pure-function tests for finding the person's messages and for the scroll target, and tests
  that the shortcut pair is registered once and does not steal the key from text editing;
- it must ship as a public frontend change with a changeset and a look check on macOS and Linux.

The pair must be free in the keymap, the terminal's keys and on Windows, macOS and Linux, and still usable
from the message input. In particular `Shift+Up` / `Shift+Down` cannot be used: they extend the text
selection in a multi-line message and are used by terminals. The pair is decided: **`Alt+Up` / `Alt+Down`**
(`Option+Up` / `Option+Down` on macOS), with the input rule in §4.5/§5.

## 2. Recommendation in one paragraph

Add a small icon-only **jump to your last message** button next to the existing **New activity** pill in
the transcript's bottom overlay, plus a pair of commands on **`Alt+Up` / `Alt+Down`** (`Option+Up` /
`Option+Down` on macOS), also in the command palette: Up steps back through the person's messages, Down
steps forward and at the bottom ends at the bottom and re-engages follow. In the transcript the keys always
work. In the message input they work when the input is empty, or when there is no selection and the caret is
on the first logical line (Up) or last logical line (Down); in the middle of a multi-line draft and with a
selection, the text editor keeps the keys (so Option+Up/Down still moves by paragraph on macOS, and text
selection/editing is untouched). The terminal keeps both keys (the bindings are not `skipShell`). Each jump
puts the target row's top edge at the top of the transcript instantly, using the existing jump settler and
the single scroll writer; follow turns off while stepping and turns back on at the bottom, through Down, the
New activity pill, typing/sending or scrolling back to the bottom. With no message from the person, the
button is hidden and the keys do nothing.

## 3. What exists today

### 3.1 Transcript scrolling

- `frontend/app/view/agent/virtualization/AgentDocumentVirtualList.tsx` owns the scroll container
  (`.agent-document`). Scroll position is a projection of the pane model, never the source of truth.
- `frontend/app/view/agent/hooks/useScrollToNode.ts` exposes `useScrollToNode()`: a signal-based command
  (`ScrollCommand { nodeId, occurrence?, seq }`) that the list watches. Today
  `AgentDocumentVirtualList.scrollToNode` **centres** the named row: it detaches follow
  (`follow.jumpToNode`), uses the layout slice's `row.start`/`row.height` for rows in the virtualised head
  or the streaming tail's DOM `offsetTop`/`clientHeight`, and either writes immediately, animates smoothly
  when the row is already on screen, or hands a far target to the jump settler
  (`virtualization/jump-settler.ts`).
- The settler (`createJumpSettler`, backed by `scroll/settle-on-node.ts`) aims at the row's **centre**,
  re-aims each frame while unmeasured rows above it are measured, and stops on user input, a newer jump, or
  its existing timeout. All writes go through `scrollTranscriptTo` in `scroll/one-way-flow.ts`, the single
  transcript scroll writer enforced by `scripts/check-transcript-scroll-writers.mjs`.
- `frontend/app/scroll/follow-controller.ts` and `follow-scroll.ts` own follow-the-bottom:
  `jumpToNode` is the transition that detaches follow for a jump; `jumpToBottom` attaches follow and pins.
  The existing ways to return to the bottom are the **New activity** pill
  (`components/NewActivityPill.tsx`, shown by `AgentViewState.newActivity` when content grows below a
  detached reader), typing in the composer (`scrollToBottom("typing")`), sending (`"sent"`), and scrolling
  back within `REATTACH_PX` (24 px) of the bottom.
- `AgentDocumentVirtualList` is inside `.agent-document-scroll-region`, which is inside
  `.agent-view-zoomed`. The pane's CSS `zoom` lives on `.agent-view-zoomed`; the scroll region's rows,
  `scrollTop`, `clientHeight` and `offsetTop` are used in unzoomed CSS px (the layout slice stores unzoomed
  positions; only rect measurements are divided by zoom). The controls after the transcript in the pane
  column (composer strip, composer, request stack) are deliberately outside the conversation's zoom and get
  the app's chrome zoom through the selector in `agent-view.scss`; the New activity pill is inside the
  scroll region and therefore follows the pane's zoom.

### 3.2 What counts as the person's message

The transcript is a list of `DocumentNode` objects (`frontend/app/agent-model/node-types.ts`). The person's
own messages are `UserMessageNode` rows (`type === "user_message"`). A `user_message` is not always the
person's own words:

- `isStartup` (the generated startup/session-context payload) and `system` (AgentMux's setup prompt) are not
  person input.
- `supervisor` turns are generated by the Swarm Supervisor, not typed by the person.
- `broadcast` messages were typed once by the person and sent to several agents; they are the person's.
- `fromDevice` messages were sent by the person from a paired device; they are the person's.
- An attachments-only message with an empty text body is still a message the person sent.
- Incoming agent messages (`agent_message`), jekts, system notes, schedules/tasks and question tool results
  are other node types (or otherwise not person `user_message` rows) and are never targets.

The existing canonical predicate for "what the person typed in this pane" is `personRequests` in
`frontend/app/view/agent/ambient-activity.ts`: `type === "user_message"` and not `isStartup`, not `system`,
not `supervisor`, with broadcast and paired-device messages included. The jump uses the same rule (minus the
non-empty-text requirement, so an attachments-only message counts) and shares a small `isPersonMessage`
helper rather than duplicating the predicate in the UI and the tests.

The rendered transcript is the loaded slice of nodes the pane holds (the live feed keeps recent turns, and
older history loads in pages). The jump works on those loaded nodes, never the DOM and never an unloaded
history page to find rows (going past the loaded ones is §4.6). A message still sitting in the composer or the pending queue is not in the document and is not
a target until it commits as a `user_message`.

### 3.3 Keybindings, composer keys and terminal keys

- `frontend/app/keybindings/defaults.ts` is the one shortcut table. `registry.ts` resolves a key against a
  `KeyContext` (`textInputFocus`, `textInputFilled`, `terminalFocus`, `viewType`, `docTabsHost`) and leaves
  keys to a focused terminal unless a row sets `skipShell`.
- `frontend/app/store/keymodel.ts` / `keymodel-dispatch.ts` dispatch a resolved row: a handler in
  `keyCommands` if one exists, else `commandRegistry.run(commandId)`. `currentKeyContext()` derives the
  flags from the focused pane and `document.activeElement`.
- The message input is the textarea `.agent-input` (inside `.agent-footer`), drawn by
  `components/agent-footer-parts.tsx`; its key handling is `components/composer-keys.ts`. Plain
  `ArrowUp`/`ArrowDown` walk queued/sent-message history using `caretAtSelectionEdge`
  (`components/composer-caret.ts`), which requires the active selection edge at the true start/end of the
  text. Modified arrows (`Shift/Ctrl/Alt/Meta + Arrow`, `components/arrow-keys.ts` `isModifiedArrow`) are
  deliberately left to the text box for selection and word/line movement, except when the global shortcut
  table resolves them. The composer also hands IME composition keys to the input and lets an open slash
  autocomplete list use the arrows.
- Agent-pane commands live in `frontend/app/view/agent/agent-view-commands.ts` and register in
  `commandRegistry` with a `when` that checks the focused agent pane.
- `docs/keybindings.md` is generated from the table (`UPDATE_KEYBINDINGS_DOC=1`; `keybindings/doc.test.ts`
  enforces it). Every key-bound command needs a palette entry (`store/command-registry-coverage.test.ts`),
  the default table's conflicts are checked by `keybindings/keybindings.test.ts` (`findConflicts`), and
  tooltips must read their shortcut through `shortcutFor()` (`keybindings/no-hardcoded-hints.test.ts`).
  `keybindings/reserved.ts` lists OS-reserved keys by platform. `host-keys.ts` forwards only `skipShell`
  global rows into focused browser panes; a row without `skipShell` is not forwarded.

## 4. Behaviour

### 4.1 Finding the target and moving through messages

- Compute the person's messages in document order with a pure helper over the nodes, e.g.
  `personMessages(nodes): UserMessageNode[]` returning only `isPersonMessage(node)` rows.
- The pane keeps a cursor: the index or id of the person's message currently at the top, or **no target**
  (the natural state at the bottom / after a reset).
- **Up (previous):**
  - no target -> the newest person message (index `n - 1`);
  - target `i > 0` -> target `i - 1` (the message before it);
  - target `0` (the oldest loaded person message) -> looks further back (§4.6); no wrap.
- **Down (next):**
  - no target -> scroll to the bottom and re-engage follow (a no-op when already following at the bottom);
  - target `i < n - 1` -> target `i + 1` (the message after it), landing at its top;
  - target `n - 1` (the newest person message) -> scroll to the bottom and re-engage follow; the cursor
    becomes no target.
- The cursor resets to no target when:
  - a newer person message appears in the document (including one sent from the composer or another device);
  - follow-the-bottom is re-engaged (Down at the bottom/newest, typing/sending, New activity pill,
    scrolling back to the bottom);
  - the current target node is no longer in the loaded document (for example a live-feed roll-off);
  - the pane is remounted or switches agent (a fresh view starts with no target at the bottom).
  Manually scrolling somewhere else without re-engaging follow leaves the cursor as it was, so Up/Down
  continue from the person's message the cursor names.
- The button (4.4) invokes the **Up** action: from no target it jumps to the newest person message, and
  repeated clicks step back like repeated Up. Down is available by keyboard and palette (no second button is
  required by this spec).
- No person message in the loaded document and nothing earlier to look in: see the decisions in §5. Both
  keys produce no action; no error, toast or modal appears. The default keybinding rows stay in the table and their command handler
  does nothing without a target; the palette entries' `when` hides them until a person message exists.

### 4.6 Past the oldest loaded message

The button says **No earlier message** only when that is known. Until then, Up at the oldest loaded
message looks further back, and the button stays enabled.

- **In the live pane,** while the pane itself can page back, Up loads an older page and lands on the
  message before the one marked. After a few pages with no message from the person, History takes over.
- **Where the live view ends** (turns have rolled off it, or a gap row lies before the marked message), Up
  opens Agent History as a tab of the same pane, at the message just before. Paging the live pane there
  would skip what rolled off.
- **With the whole current conversation loaded,** Up opens the newest archived conversation in History. With
  none archived, there is nothing earlier and the button says so.
- **In History,** Up goes on the same way: older pages, then each earlier archived conversation. One History
  tab is reused.
- **Going back:** the History tab of a pane has **Back to conversation**, and Down past the newest message
  shown returns there when the tab was opened by Up.
- **While earlier messages are being read,** whoever asked for them (this press, a scroll near the top, the
  pane's first read), a press waits for that read and goes on when it ends. In the frame of the press the
  button's arrow becomes a spinner and a line over the bottom of the transcript says **Loading earlier
  messages**. Nothing in the transcript or the strip moves for either. When the message is there, the view
  lands on it.
- **Each press made meanwhile counts** as one message more. When a page holds fewer messages than were asked
  for, the view lands on the earliest and the search goes on.
- **The person moving on calls the wait off:** Down (which also goes down as always), typing, a new scroll, a
  press in the transcript, going back to the bottom, or a newer message of theirs. The read ends by itself and
  moves nothing. The rest of a scroll that was already running at the press is not a new one.
- **A read that fails says so,** in the same place and in the button's own label. The next press tries again. In History a page that could not be read is read again
  first, before anything earlier is looked for.
- **At the real start** a press says **No earlier message** there for a few seconds.
  An unread history is not a start: with the pane's first read under way the press waits for it, and when that
  read failed, Up opens Agent History at the newest message.
- **Where the line is.** Bottom centre of the transcript, in the live pane above the strip and in History at the
  same spot of its own pane. A message lands at the top, so the line never covers the one marked. While it shows it
  takes the place of the New activity pill; the two are never stacked.
- **New activity** means something arrived below the newest row the reader has seen. Older messages coming in above
  don't count.
- **When a press opens History,** presses made in the moment it opens are not carried over to it.
- **Read ahead.** After an Up that leaves fewer than three loaded messages before the marked one, the next
  older page is read in the background, one at a time, with the reader's place kept, so most presses land at
  once. Nothing is shown for it, and nothing is read for a pane nobody walks. It stops where the live pane has
  no room for older pages.
- An **Earlier message** (a record written before messages were signed) is a stop like a message from the
  person: it is how their older words are shown.

### 4.2 The scroll target and how it moves

- Top alignment: each target row's **top edge** goes to the top of the transcript viewport (the row's
  `row.start` in the virtualised head, or its `offsetTop` in the streaming tail). No extra centring and no
  smooth animation. The agent's answer rows that follow stay below it.
- If there is not enough content below the target to fill the viewport, the browser's maximum scroll clamps
  the write: the person's message comes as high as the transcript allows and the answer sits below it. Do
  **not** add a bottom spacer or temporary blank filler to force the message to the top; the pane's
  bottom-tight invariant and scroll recorder treat blank space below the last row as a defect.
- The Down step that ends at the bottom uses the existing jump-to-bottom path (`jumpToBottom`, its follow
  re-engage and pin), not a top-aligned message target; it logs its own reason (e.g.
  `message-next-bottom`) distinct from typing/sending.
- Immediate response: the action updates the pane's cursor and starts the scroll synchronously in the press
  handler / key dispatch; for a message that is loaded the first aim is written in the same frame (no timeout,
  debounce, spinner or modal). For one that is not loaded yet, the same frame says that earlier messages are
  loading, and the scroll follows by itself when they are there (section 4.6): a press never does nothing.
  On a normally measured layout the target lands on that first write. When rows
  above the target have not been measured yet (a far jump in a cold virtualised pane), the existing jump
  settler re-aims at the top as rows measure; it keeps the same stop rules (user input, newer jump,
  timeout), and the initial write is still immediate.
- A jump replaces whatever place the transcript was still being held at. An older page that a scroll asked for
  is followed by a restore of the reader's row, and that restore must not put the view back after the jump.
- Implementation shape: extend the jump command with an alignment option (e.g.
  `ScrollCommand.align?: "top"` or a second argument on `useScrollToNode.jumpTo`) and make
  `scrollToNode` / `createJumpSettler` use a **top** aim instead of the centre aim when requested. The top
  aim is only `row.start` / `offsetTop` clamped at 0 (the browser clamps the upper end). Every write still
  goes through `scrollTranscriptTo`; no second scroll writer is added. The jump still detaches follow
  through the existing `jumpToNode` transition (log a clear cause such as `message-previous` /
  `message-next`, distinct from search), so streaming cannot pull the view back down while the person reads.
- The jump works for targets in both the virtualised head and the streaming tail; a user message row is
  always visible in the document and is never a collapsed/thinking/tool row, so no reveal or pin is needed.
- Zoom: target math uses the same unzoomed CSS px as the layout slice and scroller (`row.start`,
  `offsetTop`, `scrollTop`, `clientHeight`). `getBoundingClientRect` is not used for the top aim; if the
  build reads a rect, it divides by the pane's zoom as `scroll-memo.ts` does. The control itself lives
  inside `.agent-document-scroll-region` inside `.agent-view-zoomed`, so CSS zoom scales it with the
  conversation; it must not be added as a sibling after the scroll region (that selector is for controls
  that follow chrome zoom).

### 4.3 Follow state, reading, and returning to the bottom

- Up/previous and Down/next message jumps leave follow-the-bottom (`stickToBottom` false) exactly as the
  search jump does, so the streaming answer does not move the message the person is reading. Follow is
  never re-enabled by an arriving message while the person is detached.
- **Down after the newest message (or with no target) ends at the bottom** and re-engages follow: the tail
  is pinned again and the cursor resets to no target.
- Returning to the bottom also uses the existing paths and no new mode: the New activity pill (appears once
  content grows below the detached reader; clicking it jumps to the bottom and re-engages follow), typing
  or sending in the composer, or scrolling back to within 24 px of the bottom. On re-engaging follow, the
  person-message cursor resets to no target.
- The New activity pill's visibility condition is unchanged. Its place in the bottom overlay moves only
  enough to sit beside the new button in a shared cluster (see 4.4).
- While the agent is still streaming and the target is the newest person message, the answer grows below it;
  the message stays at the top, the growth is below, and the New activity pill tells the reader more has
  arrived.

### 4.4 The control

- A small **icon-only** button (about the kit's compact icon-button size) using the shared `Button`
  component, with an upward-arrow icon, an accessible `aria-label` ("Jump to your last message") and a
  tooltip that includes the Up shortcut from `shortcutFor("agent:message:previous")`; the label/description
  strings are added to the i18n locale files. No text is drawn inside the button at any width, so a narrow
  pane has nothing to clip.
- Placement: in `components/AgentPaneRegions.tsx`'s transcript region, inside `.agent-document-scroll-region`
  (the zoomed conversation region), as a bottom-centre overlay next to `NewActivityPill`: a small floating
  cluster with a gap, containing the jump button and, when visible, the New activity pill. Both sit out of
  flow so nothing in the transcript moves when they appear or disappear. The jump button is visible
  whenever the loaded document has at least one person message, even when the New activity pill is hidden;
  the pill keeps its existing condition and opaque elevated fill (`--elevated-bg-color`), and the new button
  uses the same opaque surface and hover tint so transcript text never shows through it. The cluster leaves
  the scrollbar gutter and the composer area clear, and narrow panes only tighten spacing via the existing
  `agent-pane` container query if needed; the button remains reachable at very narrow widths.
- Clicking the button runs the Up/previous action (newest person message, then earlier on repeated clicks).
  It is not a toggle and opens no menu.
- No focus steal: for pointer clicks, prevent the mouse-down default on the button (mouse pointer only, so
  touch/pen clicks still activate it), so clicking the button does not move `document.activeElement` out of
  the composer or another field. Keyboard activation while the button itself is focused works normally. The
  keyboard shortcuts run through the command dispatcher and never call `focus()` or blur the input.
- No modal. The button does not open a menu, popover or confirmation.
- Motion: no animation is needed for the scroll (instant write; the existing jump settler's corrections are
  invisible while rows measure). The button has the kit's normal hover/focus/active feedback; no new motion
  is introduced.

### 4.5 Keyboard pair and when it applies

- **Decided pair:** `Alt+Up` and `Alt+Down` — in keybinding syntax `alt+ArrowUp` / `alt+ArrowDown` on
  macOS and Windows/Linux, shown as `Option+Up`/`Option+Down` on macOS (`⌥↑`/`⌥↓` in the shortcut table).
  `Alt+Up` is **Up / previous**; `Alt+Down` is **Down / next and at the end bottom**.
- **Commands:** two command ids, each registered once in `frontend/app/view/agent/agent-view-commands.ts`
  through a small per-pane control bridge (like `searchControlsFor` / `messagesControlsFor`, or a new tiny
  bridge):
  - `agent:message:previous` — label "Jump to your previous message"; runs the Up action.
  - `agent:message:next` — label "Next message" / "Go to your next message"; runs the Down action, ending
    at the bottom.
  Both are palette entries (category `Agent`, icon an upward/downward arrow); the palette `when` requires the
  focused agent pane to have at least one person message. The control button runs the same previous action.
- **Default keybinding rows:** two rows in `frontend/app/keybindings/defaults.ts`, one per command,
  category `Panes` (next to `agent:focusComposer`), no `skipShell`. Each row's `when` uses a narrow context
  flag that the keybinding context provider computes for the focused pane (see "How the gate is wired"
  below), so the conditions below stay in the one shortcut table with one row per command. The key is not
  accepted while a terminal has focus: `resolveKey` skips every row without `skipShell` in a terminal, so
  the terminal/shell keeps `Alt+Up`/`Alt+Down`.
- **Where the pair applies:**
  1. **Focus in the transcript or elsewhere in the agent pane that is not a text field or terminal**:
     always. This includes the transcript body, the New activity pill, and other non-input controls.
  2. **Focus in the message input (`.agent-input` composer)**:
     - `Alt+Up`: when the input is empty, or when there is no selection and the caret is on the **first
       logical line** (no `\n` before the caret; a single-line draft counts as first line from any column);
     - `Alt+Down`: when the input is empty, or when there is no selection and the caret is on the **last
       logical line** (no `\n` after the caret; a single-line draft counts as last line from any column).
     - In the middle of a multi-line draft, with a selection (non-collapsed), or while an IME composition or
       an open slash autocomplete is active, the input keeps the keys, so text editing, selection and
       Option+Up/Down paragraph movement on macOS are not taken away. A single-line draft is both first and
       last line, so Alt+Up/Down work from any caret column there; multi-line middle lines keep text
       movement.
     - Plain `Up`/`Down` history recall in the composer is unaffected (different modifier set); the gate
       uses logical lines rather than the retired visual-line mirror measurement.
  3. **Focus in any other text field** (find bar, rename, settings fields, etc.): never. Only the message
     input gets the input rule.
  4. **Terminal focus** (including the shell drawer inside an agent pane): never; the terminal keeps the
     keys because the rows have no `skipShell`.
- **How the gate is wired:** add two narrow flags to `KeyContext` and the resolver's allowed `when` terms
  (e.g. `agentMessageUp` and `agentMessageDown`, or equivalent names), computed in the keybinding context
  provider (`keymodel-dispatch.ts` `currentKeyContext`) from the focused pane and `document.activeElement`:
  true when the focused view is an agent pane, focus is not a terminal, and either focus is not a text
  field at all (transcript/body/controls) or focus is the message input `.agent-input` with the matching
  condition (empty, or collapsed caret on the first logical line for Up / last logical line for Down, and
  no IME composition or open slash autocomplete). The two default rows then read
  `when: "viewType == agent && agentMessageUp"` and `when: "viewType == agent && agentMessageDown"`, so the
  shortcut table remains the one place the keys are defined and there is one row per command. The composer's
  own `isModifiedArrow` early return leaves modified arrows to the global shortcut dispatcher and the text
  box; the implementation must make the shortcut win (and prevent the native arrow action) when its flag is
  true, while leaving the native text action alone when the flag is false, and the two layers must be
  tested together so one press runs the action once. The command's handler is the same as the button's; it
  checks the focused pane and does nothing when no person message exists.
- **Registration is exactly once:** the default table has one row per command (per platform key), each
  command id is registered once by `registerAgentViewCommands`, and no per-pane keydown listener is added;
  the palette entry, the keybinding and the button execute the same action.
- **Docs and i18n:** add i18n keys for the command labels and keybinding labels; regenerate
  `docs/keybindings.md` with `UPDATE_KEYBINDINGS_DOC=1 npx vitest run frontend/app/keybindings/doc.test.ts`.
  `host-keys.json` is not changed by a non-`skipShell` row scoped to `viewType == agent`; the host-keys tests
  confirm browser forwarding is unaffected.
- **What was checked for each candidate (2026-12-19):**

| Candidate | Keybinding registry | Terminal | OS and message input | Verdict |
|---|---|---|---|---|
| `Alt+Up` / `Alt+Down` (Option on macOS) | Checked `defaults.ts`: no global row uses `alt+ArrowUp`/`alt+ArrowDown`. The only `alt+ArrowUp` row is `files:up` (`pane: "files"`), which applies only in the Files pane, and no existing row uses `alt+ArrowDown`. `pane:resize:up/down` uses `alt+shift+ArrowUp/Down` on Windows/Linux and `ctrl+alt+meta+ArrowUp/Down` on macOS (plus `when: "!textInputFilled"`, `skipShell`), a different chord. No chord leader or second step uses them. `findConflicts` has no overlap with the agent rows. | No `skipShell`, so the resolver leaves both to a focused terminal; no terminal row uses them. | `reserved.ts` has no rule for it on macOS, Windows/Linux or Linux. macOS uses Option+Up/Down in text fields to move the caret to the start/end of the paragraph; the composer gate keeps that action everywhere except an empty input or a collapsed caret on the first/last logical line (see §5). Windows has no system shortcut on these (File Explorer's Alt+Up is another app); Linux's measured GNOME workspace shortcuts are Ctrl+Alt/ Meta+Alt/ Meta+Shift/ Ctrl+Shift+Alt arrows, not plain Alt+arrows. | **Chosen** |
| `Ctrl+Shift+Up` / `Ctrl+Shift+Down` | `pane:focus:up`/`pane:focus:down` already use `ctrl+shift+ArrowUp/Down` on both macOS and Windows/Linux (`when: "!textInputFilled"`, `skipShell`). Taking it would rebind pane focus or require changing those rows. macOS Cmd+Shift+Up/Down (`meta+shift+ArrowUp/Down`) is instead text selection to document start/end in text fields. | Because `pane:focus` has `skipShell`, it already fires in terminals; a new binding would collide or steal keys there. | macOS Ctrl+arrows are warned as Mission Control/Spaces (`reserved.ts`); text fields extend selection with Ctrl+Shift+Up/Down on Windows/Linux and Cmd+Shift+Up/Down on macOS. | **Rejected** |
| `Shift+Up` / `Shift+Down` | No global row uses plain Shift+arrows, so it is free in the table, but it is not free in the input or terminal. | Many terminals use Shift+arrows for scrollback/selection. | Extends selection across lines in the composer (`Shift+Up/Down` is the text-selection gesture). | **Rejected** |
| `Alt+Shift+Up` / `Alt+Shift+Down` | `pane:resize:up`/`pane:resize:down` use `alt+shift+ArrowUp/Down` on Windows/Linux (`when: "!textInputFilled"`, `skipShell`); on macOS they use Ctrl+Alt+Meta+arrows. | `skipShell` resize rows also run in terminals. | Linux GNOME workspace-moving combos include `ctrl+shift+alt`/`meta+shift` arrows (warned); Alt+Shift can be a keyboard-layout switch on some layouts. | **Rejected** |
| `Ctrl+Alt+Up` / `Ctrl+Alt+Down` | No plain row, but adjacent `pane:swap` uses Ctrl+Alt+Shift+arrows. | N/A / terminal has its own Alt/Ctrl combos. | `reserved.ts` warns `ctrl+alt+arrows` on Linux (GNOME workspace switch) and `ctrl+arrows` on macOS (Mission Control/Spaces); Ctrl+Alt is AltGr on Windows/Linux layouts. | **Rejected** |
| `Meta+Up` / `Meta+Down` (Cmd on macOS) | No plain `meta+ArrowUp/Down` row, but macOS text fields use Cmd+Up/Down for document start/end. | Terminal may use Cmd+arrows. | macOS text editing conflict; Windows treats Meta as the Windows key (blocked by `reserved.ts`); Linux GNOME warns on several Meta combos. | **Rejected** |
| `Ctrl+Up` / `Ctrl+Down` | No global row, but Safari/Chrome text fields may jump/select. | Terminal commonly uses Ctrl+Up/Down (e.g. shell word/history in some readline setups). | `reserved.ts` warns Ctrl+arrows on macOS for Mission Control/Spaces; not free everywhere. | **Rejected** |
| `Ctrl+Shift+Alt+Up` / `Ctrl+Shift+Alt+Down` | `pane:swap:up`/`pane:swap:down` use `ctrl+alt+shift+ArrowUp/Down` on macOS and Windows/Linux (`when: "!textInputFilled"`, `skipShell`). | `skipShell` swap rows also run in terminals. | Linux workspace/keyboard-layout combos use similar chords (warned in `reserved.ts`). | **Rejected** |

## 5. Shortcut decision and proposed defaults

**Decided shortcut pair:** **`Alt+Up` / `Alt+Down`** (`Option+Up`/`Option+Down` on macOS). `Alt+Up` goes
back through the person's earlier messages; `Alt+Down` goes forward and ends at the bottom. The checks that
cleared it are in the table in §4.5, including `files:up` being the only existing `alt+ArrowUp` row and
being scoped to the Files pane.

**Decided rule for the message input and the macOS Option clash:** Option+Up/Down moves the caret to the
start/end of the paragraph in a textarea on macOS. The pair applies:

- always when focus is in the transcript (or another non-input, non-terminal place in the agent pane);
- in the message input only when it is empty, or when there is no selection and the caret is on the first
  logical line for Up (no newline before the caret; a single-line draft counts from any column) or last
  logical line for Down (no newline after the caret; a single-line draft counts from any column);
- never with a selection, in the middle lines of a multi-line draft, in another text field, or while a
  terminal has focus (the terminal keeps its keys); IME composition and an open slash autocomplete keep
  the keys too.

So in the middle of a multi-line draft and with a selection, Option+Up/Down keeps its native paragraph
movement/selection behavior; on an empty input or at the first/last logical line (including any column of a
single-line draft) the jump takes the key. The trade-off is deliberate: a single-line draft has no line
above/below to move to, so the jump uses the key there even though macOS would otherwise move to the
paragraph's start/end.

The rest of the spec is the proposed default behaviour, awaiting approval:

1. **Stepping:** Up starts at the person's newest message from the bottom, then goes earlier; Down goes
   forward and after the newest message jumps to the bottom and re-engages follow; no wrap; the cursor
   resets on a new person message, returning to the bottom, a rolled-off target, or a pane remount.
2. **No person message yet:** with nothing earlier to look in, hide the control; both keys and palette
   entries do nothing. When older history may exist, the control shows and looks there (§4.6).
3. **Short answer below the message:** scroll to the message's top and let the browser clamp at the true
   bottom; the message sits as high as possible with the answer below it, with no artificial blank space
   (consistent with the pane's bottom-tight invariant).
4. **Auto-follow:** the jumps detach follow; Down at the newest/bottom or the existing return paths (New
   activity pill, typing/sending, scrolling to the bottom within 24 px) re-engage it.
5. **Control and placement:** a small icon-only button in the bottom overlay next to the New activity
   pill, inside the zoomed transcript region, visible whenever the loaded document has a person message;
   it runs the previous action; label in tooltip and `aria-label`; no header button and no menu; it does
   not steal focus.
6. **Scope of the walk:** the loaded transcript document first, then older history (§4.6). It uses the
   existing paging, history and archive calls; no new store or RPC is added.

## 6. Build plan (one PR)

- `frontend/app/view/agent/` pure helper (e.g. `jump-to-message.ts`): `isPersonMessage`,
  `personMessages`, and the previous/next cursor selection (pure functions with tests); reuse the
  predicate for `personRequests` where practical.
- Extend `hooks/useScrollToNode.ts` (`ScrollCommand` gets an alignment option, default centre) and
  `virtualization/AgentDocumentVirtualList.tsx` + `virtualization/jump-settler.ts`: a `top` aim that uses
  `row.start` / `offsetTop`, instant write through `scrollTranscriptTo`, existing settler stop rules and
  follow detach. Keep the existing centre jump for search/reveal. The Down-at-bottom step calls the existing
  `jumpToBottom` path with a distinct reason.
- Wire the two pane actions and cursor through the agent input/controls bridge
  (`agent-view-input.ts` / `agent-view-layout.tsx` / `agent-view-controls.ts` or a small new bridge like
  search's), passing the loaded `shownDocument` nodes, the scroll `jumpTo` and the bottom jump.
- Add the icon button beside `NewActivityPill` in `components/AgentPaneRegions.tsx` and its styles in
  `styles/_document.scss` (bottom-centre cluster, opaque fill, narrow-pane spacing); update
  `NewActivityPill` layout/tests and any wiring snapshots (`agent-view.wiring.*`).
- Register `agent:message:previous` and `agent:message:next` once in `agent-view-commands.ts`; add the two
  rows to `keybindings/defaults.ts`; add the composer-eligibility context/handling and its tests; add i18n
  strings; regenerate `docs/keybindings.md`; update the spec index row when this spec ships with the code.
- No changes to srv, host, RPC types, the transcript store, the agent protocol, or settings.

### Acceptance criteria

- With a person message and an agent reply below it, pressing `Alt+Up` (Option+Up on macOS) or clicking the
  icon puts the person's newest message at the top of the transcript (or as high as the scroll clamp
  allows), immediately, with the reply below and follow-the-bottom off.
- `Alt+Up` again goes to the person's previous message; at the oldest loaded one it stays put. `Alt+Down`
  goes to the next message; from the newest message (or with no target) it ends at the bottom and
  re-engages follow. A new person message or returning to the bottom resets to no target.
- With no person message, the button is absent and both keys/palette entries do nothing; startup, system,
  supervisor, agent, jekt and tool rows are never targeted; broadcasts, paired-device messages and
  attachments-only messages are targeted.
- The pair works from the transcript and from the message input under the §4.5 gate (empty, or no selection
  and caret on the first/last logical line); with a selection or in the middle of a multi-line draft the
  text box keeps the keys; plain Up/Down history recall is unchanged; the terminal keeps the keys.
- Focus stays in the composer after a pointer click and after the shortcuts; no modal, spinner or animation
  delays the scroll.
- At 100% and 150% pane zoom the control scales with the transcript and the target still lands at the top
  in unzoomed layout coordinates; in a narrow pane the icon-only button stays reachable, does not overlap
  the New activity pill, scrollbar or composer, and the cluster positions without clipping.
- The default table has one row per command for the pair, `findConflicts` is empty, the reserved-key test
  stays green, browser host-key forwarding is unchanged, the shortcut/palette/button execute once, and
  `docs/keybindings.md` is regenerated.

## 7. Test plan

- **Pure target/step tests:** `isPersonMessage` / `personMessages` exclude `isStartup`, `system`,
  `supervisor`, `jekt_message`, incoming `agent_message`, system notes and tool/question rows; include
  broadcast, `fromDevice` and attachments-only `user_message` rows; empty document and agent-only
  conversation give no results; Up from no target -> newest -> previous -> ... -> oldest (stays); Down from
  no target -> bottom; Down from oldest -> ... -> newest -> bottom; no wrap; cursor resets on a new person
  message, on follow re-engagement, on a rolled-off target and on a fresh pane; the same actions are shared
  by button, palette and keys.
- **Scroll-target tests:** a top-aligned aim returns `row.start` / `offsetTop` clamped at 0 (not the
  centre), never requests smooth scrolling, and the browser's max clamp leaves the answer below; at 150%
  zoom the unzoomed target is unchanged; virtualised-head and streaming-tail rows both work; the message
  jumps detach follow through `jumpToNode`; Down at the bottom calls the bottom jump, re-engages follow and
  pins; the settler re-aims while rows measure and aborts on user input, a newer jump, or timeout; no
  scroll write occurs outside the existing one-way-flow writer gate.
- **Component tests:** button hidden without a person message and shown with one, even when the New
  activity pill is hidden; clicking runs the previous action once; pointer-down prevents focus steal while
  a composer textarea keeps focus; keyboard activation and `aria-label`/tooltip include the label and Up
  shortcut; the button has no text content so it cannot clip in a narrow pane; the cluster keeps the pill's
  condition and the opaque elevated surface test; no modal is opened.
- **Shortcut/registry and composer tests:** `keybindings.test.ts` resolves `Alt+Up`/`Alt+Down` to
  `agent:message:previous`/`agent:message:next` in the agent transcript context; resolves from the message
  input when empty and on the first/last logical line, and does **not** resolve with a selection, in a
  middle multi-line position, in another input, in another pane, or in a terminal; `findConflicts` is empty
  and `reserved.test.ts` stays green; `host-keys` tests show browser forwarding is unaffected; `keysFor`
  returns the expected keys; one default table row per command and one command registration exist;
  `command-registry-coverage` sees the palette entries; command dispatch runs the action once per press
  (composer and global dispatch do not both run it); the generated `docs/keybindings.md` matches; the
  tooltip uses `shortcutFor` (no hardcoded hints); IME/autocomplete and slash-picker guards are covered.
- **Visual checks:** look check on macOS and Linux (required for visible UI changes) at 100% and 150% pane
  zoom, a narrow pane (about 260 px and narrower), light and dark themes, with the New activity pill shown
  and hidden, from the transcript and from the composer (Option+Up/Down on macOS, Alt+Up/Down on Linux),
  and with the composer focused before and after a click; report pass/fail with screenshots on the PR.
  Windows/author desktop checks are part of developing the PR.
- **Commands run locally:** the changed vitest files, `npx tsc --noEmit -p tsconfig.citypecheck.json`,
  and the style test for the transcript overlay; CI runs the full suite.

## 8. Risks and edge cases

- **Unmeasured rows:** a far jump in a cold virtualised transcript can settle over several frames as rows
  above are measured. The first write is immediate; corrections use the existing settle loop (with its
  existing 5 s bound and user-input abort). No smooth scroll is used, so there is no animation delay.
- **Streaming answer:** while detached, the answer below the target can grow and reflow; because follow is
  detached, no pin pulls the view back down, and the New activity pill appears when content arrives below.
  If rows above the target are still being measured, the settler re-aims; a user wheel, touch, key scroll
  or drag cancels it at once.
- **New message from the person/device while reading:** the cursor resets to no target; the next Up
  targets the new newest message and the next Down ends at the bottom. The new row may be in the streaming
  tail while older rows are virtualised; the settler's tail path uses the DOM offset.
- **Roll-off/history:** if the current target leaves the loaded document, reset to no target. Messages
  that rolled off are reached through History (§4.6), never by paging the live pane across the hole.
- **Text editing on macOS and multi-line drafts:** Option+Up/Down and Alt+Up/Down native text movement stay
  in the input except at an empty input or the first/last logical line with no selection. Logical lines
  (newlines) are used rather than visual wrap; a single-line draft is both first and last so the keys work
  from any column, while the middle lines of a multi-line draft keep paragraph/line movement. IME
  composition and an open autocomplete list keep the keys.
- **Files pane and Alt+Up:** `files:up` owns Alt+Up only inside the Files pane (its pane key match takes
  precedence there); the agent-pane rows are scoped to `viewType == agent` and do not change Files.
- **Focus and pointer types:** mouse-down prevention must be mouse-only so touch/pen activation still
  clicks; keyboard activation and Tab focus remain standard. The command must not call `focus()` or
  blur any field.
- **Zoom:** keep the control inside `.agent-document-scroll-region` (pane zoom), not among the chrome-zoom
  siblings after it; keep the top aim in unzoomed CSS px. Fractional zoom rounding is checked in the
  zoom test.
- **Narrow panes:** the icon-only button plus pill cluster is measured at narrow widths and in the look
  check; no horizontal overflow or overlap with the scrollbar or composer. The button keeps its accessible
  name when its visual label is absent.
- **No scroll geometry changes:** no bottom spacer or temporary padding; the bottom-tight invariant and
  transcript scroll writer gates have tests that must stay green.
