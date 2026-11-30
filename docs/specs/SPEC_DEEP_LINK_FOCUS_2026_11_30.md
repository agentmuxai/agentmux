# Deep links and a pane's default focus: one facility

**Status:** active. Approved by the operator 2026-11-30 with decisions D1 to D3 as recommended. Builds on `SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md` (D10, G13, R15). Build: task #48886.

## 1. What is asked

Many panes put the caret in a field when they open or are focused: a filter, a search box, a command input. A deep link opens a pane at a place (a Vault entry, a Kanban task, an Audit row). The two must not fight: the pane's default focus must never take the place from the person, and the link must never take the person's caret while they type.

- One facility, used by every surface, not a fix per pane.
- An audit of every deep-linkable view: its default focus, and whether it conflicts with the link's place.
- What the person sees at the end, for a person's own open and for an agent's.
- A check in the repo that keeps on-open focus going through the facility, and a test per surface.
- The migration order and the look checks.

## 2. What exists today (read from the code)

### 2.1 How a pane gets focus

- The focus manager (`store/focusManager.ts`) gives a pane focus through `giveBlockFocus` and its target, in order: the view's `giveFocus()`; else the first visible `[data-pane-focus]` element; else the block's hidden input. `FilterInput` sets `data-pane-focus` by default, so a pane with a filter and no `giveFocus` focuses its filter. Coming back to a pane selects the filter's text.
- A view may also ask on mount (`focusManager.claimFocusOnMount`), and a form field may focus itself when it renders (`autofocus`, which `TextInput` turns into `focusOnOpen`, and `focusWhenRendered`).
- A person's open goes through the window's open-or-focus, which focuses the pane. An agent's open writes the place to the pane and shows it without focus.
- The first build of the deep links framework gave a person's open of a Settings row or a Vault entry focus on the place (G13: `deeplink:focus`), with a 1.5 s guard against the pane's late focus. The Vault fix (#48887) added the first part of this facility: a place a link marks holds its pane's default focus for the 3 s of its mark, and the focus manager asks it first (`util/link-focus.ts`).

### 2.2 The audit

One row per view with deep-link places. "Conflict" means the default focus can land on an input while or after the place is shown.

| View | Places | Default focus | How the place is shown | Conflict |
|---|---|---|---|---|
| Settings | section; a setting row (anchor); Kanban board | the top search (`data-pane-focus`) | section selected; the row scrolled to and marked (`markPlace`), focused on a person's open | **Before the row exists** (a person's open focuses the search first) and once the 3 s end. The Keyboard section's own search is shadowed by the top one |
| Vault | section; entry; request | the list filter | entry: section selected, row marked, focused on a person's open; request: the form opens and its field focuses itself | **Before the row exists**; the request form wins only by timing (the filter is focused first) |
| Connectors | section; card (anchor) | the section's filter | section only: **the card anchor is read and dropped**, and no "not found" is said | Not today (nothing shown). Selecting a card moves focus into its details, which an agent's open must not do |
| Memory | section; Personal memory of an agent | Personal: the agent filter; others: none | the agent is selected, which replaces the grid and its filter | Only before the grid is replaced |
| Kanban | task; board; open pull requests; a board's task | the Find box | the task's drawer opens; nothing is scrolled, marked or focused | **Yes**: a person's open puts the caret in Find, with the drawer open and nothing focused in it |
| Swarm | section | the filter | **nothing reads the place**: the link opens the Swarm as it is | No place to keep |
| Audit | an agent; a sound; a message; section | the agent filter | agent: its name written into that filter; sound and message: the row lit for 4 s and scrolled to, not focused | **Yes** for sound and message: the caret goes to the agent filter |
| Editor (and media) | a file, a line, an offset | the text editor | the cursor at the line, scrolled to the centre | No: the target is the editor. Viewers without a text editor focus nothing |
| Files | a folder, a selected entry | the list | the entry selected and scrolled to | No: the list holds the selection |
| Help, Shortcuts, Toolchain, Tower, Atlas, Drone, System info | none (the view only) | a filter, or none | none | No place to keep |

Views a later build adds (agent, terminal, browser, widgets) have their own focus targets (the composer, the terminal, the page) and no place shown yet; they adopt §3 when their places are built.

## 3. The facility: a link's claim on its pane's focus

### 3.1 Requirements

- **F1. A link that names a place in a pane claims the pane's default focus** from the moment the resolver writes the place to the pane until the place is shown and its mark ends (3 s), or until the person acts (F6), whichever is first. A new pane is created and may be focused before the resolver knows its id, so the claim is written into the new pane's meta with the place (the time of the ask) and holds from the pane's first moment; a pane the open finds is claimed before the open focuses it.
- **F2. While the place is pending** (written, not yet shown: the list still loading, the section still mounting), the pane's default focus goes to the pane itself (its hidden input, so its keys still work), never to a field. A pending claim that no view resolves ends after 2 s, and the pane's default focus is as before.
- **F3. Once the place is shown,** the view resolves the claim with the place's element (`markPlace` does it for every view that marks). From then until the claim ends, whatever focuses the pane focuses the place. A place a re-render takes off the page (a list refreshed under it) leaves the claim pending until the view shows the new element; a view whose list can refresh marks the new row again while the mark lasts. A view whose target is itself a field (the request's form in the Vault, the text editor at a line, the agent filter that holds the agent's name in the Audit) resolves the claim with that field.
- **F4. Every on-open focus asks the claim.** `giveBlockFocus`, `claimFocusOnMount`, `focusOnOpen` and `focusWhenRendered` (and so every `autofocus`) do nothing to a field of a pane with a live claim unless that field is the claim's place. No other code in a view focuses a field when it opens (F7).
- **F5. A link's place may be missing** (§8 of the framework spec): the view releases the claim, says why in its own notice, and the pane's default focus is as before.
- **F6. The person's own act ends it.** Any key ends every claim at once, and so does a press on a control (a field, a button, a link, anything focusable); a click into the filter then focuses the filter as always. A press on a pane's header or empty space only selects the pane: the claim stays, and the pane's focus goes to the place.
- **F7. One place to change it.** The claim is in `util/link-focus.ts`; the focus manager and the two focus helpers are its only readers; the resolver and `markPlace` are its only writers.

### 3.2 With the rule that a link never takes the person's caret

- An agent's open takes no focus: the claim never moves focus by itself, it only answers what in the pane gets the focus it is given. While the person types elsewhere, nothing in a claim reaches their caret.
- An agent's open while the person types or composes is already queued (framework spec G6, G9); the claim starts when the queued open runs.
- A person's open moves focus to the place once it is shown (G13). The claim replaces the 1.5 s guard of the first build: the guard was a partial claim.

### 3.3 What the person sees at the end

| Open | Place shown | Focus after |
|---|---|---|
| A person's own (a click, the palette, a toast) | selected, scrolled to, outlined 3 s | on the place, until they act |
| An agent's | selected, scrolled to, outlined 3 s | unchanged: where the person had it. If they select the pane in the 3 s, on the place |
| A link with no place (a view or a section) | the view or section | the pane's own default, as today |
| A place that is missing | the view, with its notice | the pane's own default |

## 4. The check and the tests

- **F8. A check like R15's** (`deeplinks/focus-check.test.ts`): it counts, per file under `frontend/app` and outside tests and the facility, the ways a field is focused on open without the claim: a raw `.focus(` in a mount, effect, frame or microtask callback. A view's own `giveFocus` is not counted: the focus manager asks the claim before it. Today's counts are listed; a count may come down, never go up, and a file with fewer lowers its number. `autofocus`, `focusOnOpen`, `focusWhenRendered` and `claimFocusOnMount` are not counted: they ask the claim (F4). A fixture shows the check can fail.
- **F9. A test per surface with a place** (Settings, Vault, Connectors, Memory, Kanban, Audit, Editor, Files): open each place through the resolver into the real view with a pane around it, then focus the pane the way the focus manager does; assert the place stays selected and shown, and the focused element is the place (or, for an agent's open before the pane is focused, unchanged), never the pane's filter. One more case per surface: a key press ends the claim and the pane's own default focus is back.
- **F10.** A unit test of the claim: pending, resolved, missing, the 2 s and 3 s ends, a key, a press on a control and a press on the pane's header, a place removed from the page.

## 5. Migration order

Each step is one PR.

1. **Vault entry and Settings row.** The held place (done in #48887).
2. **The pending claim and the helpers.** The resolver claims on write (F1, F2); `focusOnOpen` and `focusWhenRendered` ask the claim (F4); `markPlace` resolves it (F3); the 1.5 s guard goes. Covers the window before the Settings row and the Vault entry exist, and the Vault request (the form's field resolves the claim). The check of F8 with today's counts.
3. **Kanban.** The task's drawer resolves the claim with its heading (made focusable), scrolls the card into view and marks it.
4. **Audit.** The sound and message rows resolve the claim with the lit row (`markPlace` instead of its own 4 s light); the agent place resolves with the agent filter that holds the name.
5. **Settings Keyboard section.** The section's own search, not the top one, when a link names a shortcut row; the request path that Help uses joins the resolver.
6. **Connectors card.** The card anchor is shown (selected, scrolled to, marked) and resolves the claim; selecting a card from a link does not move focus into its details on an agent's open; a missing card says so.
7. **Memory agent** and **Swarm section.** Memory resolves with the selected agent's header. The Swarm section is either read by the pane or removed from the registry (a link to a place nothing shows is refused, not silently ignored).
8. **Editor and Files.** Tests only (F9): their targets already are their default focus.
9. **Later builds' views** (agent, terminal, browser, widgets) adopt the claim when their places are built.

## 6. Look checks

The caret's place counts as a visible change. Steps 1 to 7 each get a look check on macOS and Linux, per item: a person's open and an agent's open of each of the surface's places (where the caret is, the place outlined and in view), the pane selected within the 3 s, a key press ending it, and the same pane opened with no link (the field focused as before). Step 8 changes nothing visible.

## 7. Decisions wanted

- **D1. Focus after an agent's open.** Unchanged, with the place taking the pane's focus only if the person selects the pane in the 3 s (recommended). The alternative, focus on the place, breaks the rule that an agent's open takes no focus.
- **D2. How long a pending claim waits.** 2 s (recommended): longer than a list's first load, shorter than a person's patience with a pane that will not take their keys.
- **D3. Swarm's section place.** Have the pane read it (recommended: the supervisor and broadcast sections are what people are sent to), or remove it from the registry.

## 8. Tests, one per requirement

| Requirement | Test |
|---|---|
| F1, F2, F5, F6, F10 | The claim's unit test |
| F3, F4 | The focus manager and helper tests: a live claim's place gets the pane's focus; a field that is not the place is not focused on open; the place's own field is |
| F7 | The check's fixture: a writer or reader outside the facility fails it |
| F8 | The check on the tree and on a fixture |
| F9 | The per-surface tests of §4 |
