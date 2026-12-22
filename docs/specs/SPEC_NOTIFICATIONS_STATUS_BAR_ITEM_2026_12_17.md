# Spec: a notifications item in the status bar: the history of every toast, and notices raised at start

**Status:** active. Approved 2026-12-17 with all seven decisions of section 10 as recommended; written for task #50410, built as #50411 in the five slices of section 9. Slice 1 (the record) is under way. Author: Agent2-6.
**Scope:** `frontend/app/store/flash-notifications.ts` and `frontend/app/notification/` (the toast store and its bubbles), `frontend/app/statusbar/` (the item, its panel, the registry), a small srv store and RPC for the kept list (`crates/srv-core`, `crates/srv`), the Vault's plain reads for the first notice (`crates/srv-core/src/backend/vault`).
**Related:** `SPEC_STATUS_BAR_COMPACT_SUMMARY_AND_VAULT_REQUESTS_2026_11_15.md` (the summary this item sits beside), `SPEC_ATTENTION_TOAST_WITH_LINK_TO_AGENT_2026_11_02.md`, `SPEC_RECOVERY_NOTICES_AND_TOASTS_2026_10_16.md` (incidents, which keep their own record), the sibling spec for splitting the waiting summary (`SPEC_STATUS_BAR_SEPARATE_ITEMS_2026_12_17.md`), `SPEC_OS_NOTIFICATIONS_SYSTEM_2026_09_24.md`.

## 1. The ask

The operator asked for one more item in the status bar for notifications. It keeps a history of the toasts, so one that went by while the person was busy or away can be found again. It also holds notices that AgentMux plants itself when it starts or when something happens, "review the Vault" being the first, and others as they come up. This is the operator's own request, so it is covered by the feature freeze's exception.

## 2. What is there today

- **Toasts are a list in memory, one per window.** `pushNotification` puts a `NotificationType` in the signal `notifications` (`store/flash-notifications.ts`); the store keeps at most 20 (the oldest ordinary one goes first) and each goes at its expiry, when closed, or on "Dismiss all" (`usenotification.tsx`). Nothing is kept: once a toast is gone the words are gone, and so is a toast that a Do Not Disturb period held back. A window that is closed takes its list with it.
- **97 distinct toasts are raised from about 60 files** (Appendix A lists them by area with what each says, whether it has a button, and whether it is recorded), and three flash errors go to a store of their own. An action button is a key into a table of functions that live as long as the toast offers them (`setNotificationAction`), so a button works only while its toast is up. An Undo is an example of why: its function is a closure over the thing it undoes.
- **The state of things that wait on the person is not a toast.** The status bar's summary (`SummaryStatus`, `summary.ts`) is computed from live state (agents waiting, asks, browser, Vault requests, signed-out agents, quota, held messages, Kanban tasks) and keeps a row until it is answered. The attention toast announces a new row once and says in its own header that the summary keeps the row (`attention-toast.ts`).
- **Other places already keep a list:** the backend item's "Recent incidents" (kept by the host, acknowledged across windows and starts: `init/incidents.ts`, `RecentIncidents.tsx`), `HealthNotices` (live performance signals in the backend panel), `LowDiskNotice` (a panel on the disk readout once for each crossing), the update and version-skew items, and the last-sound item (the one last chime). None of them is a history of events and none needs to become one.
- **The status bar's registry** (`statusbar/status-bar-registry.ts`) takes an item by id, side and order, with a fit tier that says when a narrow bar drops it, and `slotDropAt` keeps an item while it has something to say (the summary while anything waits). A panel from an item is an `AnchoredPopover` (the disk, host and summary panels): never a modal.
- **The phone and the OS** have their own paths: the `Notify` tool sends to the person's phone, and srv's router raises the operating system's notifications for agent events (turn done, waiting). Neither is a toast and neither is in this item (section 7).

## 3. The item

- **One bell in the status bar**, id `agentmux:notifications`, right side, **order 290, immediately before the agents item (300) of the split summary** (settled with the sibling spec, which reserves 290 for it), so the two groups read as "what happened" then "what waits". Fit tier 3, and kept while a notice is open, as the summary items are kept while they show. It is registered on its own, not through the builtins list, so it does not collide with the split.
- **The badge** counts what is unread (99 is shown as `99+`); none when nothing is. The bell turns red while an unread error is in the list, amber for an unread warning, and is quiet otherwise. The tip says "3 unread notifications" or "Notifications". It is a button with `aria-haspopup="dialog"` and `aria-expanded`, as the version chip is.
- **It never asks for attention itself.** No sound, no animation, no toast from the bell. What is new is the badge.

## 4. The history

**What is kept.** Each toast, when it is raised, becomes a row, unless its sender says it is not a record: `history: false` on the toast. Appendix A marks the 22 that say so: progress ("Pasting…"), the attention toast (the summary keeps that one), a toast that only repeats a state another item keeps live, a confirmation of the person's own click that tells them nothing they did not just see (copied, pinned, an undo's result), and the chat preview (the person's own message text stays out of a kept list). A toast raised again under the id of one still showing replaces that row (a rewritten toast is one row). `pushFlashError`'s errors are rows too. Everything else is kept, including a toast held back by Do Not Disturb: that is the point of it, and why holding a toast back is safe.

**A row.** `{ id, at_ms, source, type, icon, title, text, messageKey, messageParams, action, state }`:
- `source` is a short area key the sender gives (`agents`, `vault`, `update`, `network`, `files`, `app`), `app` when it gives none; the panel shows it as a small label and filters by type, not by source.
- `text` is the toast's plain words; `messageKey` and its params are kept as well so the panel draws the same place links and is translated in the language of the day it is read.
- `action` is a **durable action** or nothing (below). The toast's `debug` details are not kept.
- `state` is `unread` or `read`.

**Durable actions.** A toast's button today is a closure key and dies with the toast. A row keeps an action only if it can be described as data: `{ kind: "open-pane", blockId }`, `{ kind: "open-settings", page }`, `{ kind: "open-vault", section }`, `{ kind: "open-url", url }` (a link the person can already click), `{ kind: "install-update" }`, `{ kind: "go-to-agent", agentId }`. The sender writes it next to the closure (`durableAction`), and the toast still uses the closure. A row's button is shown only while its target exists (the pane is open, the agent is registered); otherwise the row shows the words with no button. A toast whose button only makes sense at the moment (an Undo) keeps its words and no button. Appendix A marks which toasts can carry a durable action.

**Where it is kept.** In srv, for the whole app, not in each window and not in memory: a row survives a restart and is the same in every window. A table of its own in the app's main store, no key and no sealing (a toast is plain words by rule, and a sender must never put a secret in one). **It stays on this computer:** it is not synced to another machine, not sent to a phone, a relay or an agent, and not part of a diagnostic copy unless the person copies a row's text. The cap is **200 rows and 30 days**, oldest first; trimming runs when a row is added. **Clear** deletes every row. A setting `notify:history` (default on) turns recording off; turning it off does not delete what is there.

**How a window records.** `pushNotification` calls `record` (fire and forget) and the toast shows at once whatever the answer. If srv is not reachable the row waits in a queue of 50 and is sent when it is. srv answers a change to the list with one event (`notifications:changed`, carrying the unread count) that every window reads to set its badge; a window reads the list itself only when its panel opens. Routes: `notifications.record`, `.list`, `.mark_read` (ids or all), `.remove`, `.clear`, `.notices` (section 6), all typed in `rpc-types`, `gen-rpc-stubs --check` clean, and refused for a caller that is not the person's own window or the host.

**Read and unread.** A row is unread until the person has seen it. A toast the person closes with its X or acts on is read at once; one that goes by on its own is unread. Opening the panel shows the unread rows marked "new" and marks them read when it closes. "Mark all read" is in the panel's header.

## 5. The panel

An `AnchoredPopover` above the bell (placement top-end, `fitHeight`, 380 px wide, never wider than the window less 16 px), as the disk and summary panels are. Chrome zoom: sizes in the units the other popovers use, checked at 100%, 150% and 200%. No modal anywhere; Esc, a click outside and the bell close it.

```
┌ Notifications ─────────── Mark all read   Clear… ┐
│ To review                                         │
│ ▸ Vault: 7 entries to review                      │
│   2 expired, 3 refused by their site, 2 same      │
│   [Open the list]   [Snooze ▾]   [Dismiss]        │
│───────────────────────────────────────────────────│
│ [All] [Unread 2] [Errors 1]                       │
│ ● ⚠ Update failed to download            4 min ago│
│     The update could not be fetched. Try again.   │
│     update                    [Try again]      ×  │
│   ✓ Layout saved                         1 h ago  │
│     "Work" was saved.                             │
│     files                                      ×  │
│ …                                                 │
└───────────────────────────────────────────────────┘
```

- **To review** (section 6) is on top while any notice is open; each has its words, one line of why, a primary button that goes to the place, **Snooze** (one day, one week, until the next update) and **Dismiss**.
- **The list**, newest first: an icon for the type, the title, when (relative, the exact time in the tip; a date after 7 days, as the toast shows it), the plain words (two lines, the rest on a click), the source label, the durable button if it still applies, and an X that removes the row. Filters: All, Unread, Errors. An unread row has a dot.
- **Clear** asks inside the panel: the list is replaced by one line, "Clear all 37 notifications?" with Clear and Keep. Not a modal.
- **Empty:** "Nothing yet. Notices, and the toasts you have seen, are kept here for 30 days."
- **Keyboard and reading aloud:** the list is one tab stop with Up and Down between rows, Enter on a row runs its main action, Delete removes it, Esc closes. The panel is a dialog named "Notifications"; rows are list items. The badge is not a live region (a toast already announces itself, `toast-announcer.tsx`).
- **A mock-up from a task dev build** is not made in this spec: no build runs on the operator's own machine, so the picture follows from the first build slice on a test host (section 9).

## 6. Notices raised at start

**What a notice is.** A thing that is true now, that the person should look at, and that no other status item or panel is already keeping live. The signed-out agent, the update that is ready, a held message and a quota stop are live state with their own items, so they are not notices (they would be said twice). "Review the Vault" is, because nothing keeps it.

**A check** is a small typed object in one list (`notification/notice-checks.ts`):

```
{ id, runOn: ("start" | event name)[], run(ctx) -> Finding | null }
Finding = { key, subjects: string[], severity, titleKey, messageKey, params, action: DurableAction, snooze: ("1d" | "1w" | "version")[] }
```

`run` asks srv for facts (one plain read) and returns nothing when there is nothing to say. Checks run once after the first window is ready (a few seconds after the grace the attention toast uses), again on the events they name, and at most once an hour each. They never open anything and never take focus.

**Its life.** `open` while the check still finds it. When the check no longer finds it, the notice is gone: done, no row. Snoozed hides it until the time or the next update. **Dismiss records the subjects it was dismissed for** (for the Vault: the entry ids), and the same subjects are never raised again; entries that were not there when it was dismissed raise a new notice that says how many are new. That is what "never repeats once handled" means in the data. The state (open, snoozed with until, dismissed with subjects) is kept in srv with the history.

**No toast storm.** A notice never toasts on its own. After a start's checks have run, if at least one notice is new (never raised before) and Do Not Disturb is off and a window is in front, **one** toast says "3 things to look at" with an Open button, for ten seconds, under a fixed id so it is rewritten and never stacks, and not in the history (its notices are). Settings: `notify:notices` (default on) turns the checks off, `notify:notices:toast` (default on) turns the one toast off.

**The first notice: Vault review**, built only from plain reads, no key and no value (the Vault's owner confirmed they exist or are small helpers over `vault_list()`; nothing here needs the Vault unlocked):

| Fact | Source | Opens |
|---|---|---|
| Changes by agents the person has not seen; proposals waiting | `agent_changes::list`, `proposals::list` (all of it through the Vault's host op `review`, task #50413, no argument and no key: `{ expired, refused, no_site, unused, never_used, duplicates, agent_changes, proposals }`, each group `{ count, entries: [{ id, label }] }`, duplicates `{ count, groups }`, changes `{ count, seqs }`; the pane filter is named `review`) | the pane's changes strip (exists) |
| Entries past their date | `expiry::expired` over the rows | the list with "Expiring soon" on (exists) |
| Logins a site refused | the `signins::REFUSED` tag | a review filter (to add) |
| Logins with no site | a helper over the rows (to add) | a review filter |
| Same site, user, realm and Vault | `tidy`'s own comparison, a public helper (to add) | a review filter |
| Not opened for 90 days | `last_used_at` over the rows (to add) | a review filter |

The notice is **one**: "Vault: 7 entries to review", the breakdown on the second line, the subjects the entry ids, opening one "To review" section in the pane that the Vault's owner adds (decision 4). Entries of a person-only kind show their label and nothing else. Agent uses that the Vault itself flags as unusual join this later, when their notices land (#10385).

## 7. Beside the other things

- **The split of the waiting summary (task #50408)**: its items stay **state** (what waits on the person now, computed, gone when answered, no history); the bell is **events** (what was said, kept) and the notices above. The attention toast is not in the history; the bell never counts a request that the summary counts. The two share one badge style, and `slotDropAt` takes one more flag (unread notices). The sibling spec's items are `agentmux:summary-agents` (300, tier 2), `-asks` 310, `-browser` 320, `-vault` 330, `-signedout` 340, `-quota` 350, `-held` 360, `-tasks` 370, `-ended` 380 (tier 2, the two-minute ring of asks that already ended; it is not the bell). While one of those states shows, that item owns it, so no toast that only announced it is a row here; a still-signed-out agent is `-signedout`, so no start-up notice says the same fact. Review the Vault and an update that is ready are the bell's.
- **`HealthNotices`** (live signals in the backend panel) stays: it is state. **`LowDiskNotice`** stays as the panel on the disk readout, and each crossing also adds one history row, so a person who closed the panel can read what it said.
- **Incidents** keep the host's record and its acknowledgement; the persistent incident toast is a row like any other, with the durable action "Open Recent incidents". The list of incidents remains the record.
- **The last-sound item** is unchanged.
- **OS notifications** for agent events and the phone's `Notify` are not in this item. The row's `source` leaves room for the first to join; they are many (every turn that ends) and would drown the rest, so they are not in the first build (decision 5).

## 8. Settings

`notify:history` (default on), `notify:notices` (default on), `notify:notices:toast` (default on), documented in `schema/settings.json` and the Settings page with the other notification settings. Do Not Disturb (`notify:pause:until`) holds back toasts and the one start toast; it never stops a row being recorded or a badge being counted.

## 9. Build, tests, checks

Slices, each a PR with its tests, the first two with look checks on macOS and Linux (100% and 150% chrome zoom, dark and light, a narrow window):
1. **The record.** srv table, routes, event, caps; `pushNotification` records; `history: false` and `source` on the toasts of Appendix A; the queue while srv is away. Tests: caps at 200 rows and 30 days, a same-id toast is one row, DND-held toasts are rows, a restart keeps rows, two windows see one list, `gen-rpc-stubs --check`.
2. **The bell and the panel.** Item, badge, tiers, panel, filters, clear with its inline question, read rules, keyboard. Tests: the badge counts and caps, the read rules (X and action read, expiry unread), clear removes everything and nothing else, a narrow bar drops the bell last of the readouts, Esc and focus return.
3. **Durable actions.** The type, the registry, the conversion of the toasts that can have one; a row's button hides when its target is gone.
4. **The notice checks and the Vault review**, with the Vault's helpers and its "To review" section (the Vault's owner builds those; this slice waits for them).
5. **The Settings page and the docs page.** (The three settings, `notify:history`, `notify:notices` and `notify:notices:toast`, land with slice 4, which reads them; slice 5 gives them their controls in Settings and writes the page.)

## 10. Decisions for the operator (recommendation first)

1. **Where the history lives: in srv, for the whole app, 200 rows and 30 days, across restarts** (recommended). The alternative is each window's memory, which loses everything at a restart and shows a different list in each window.
2. **What counts as read:** a toast closed with its X or used is read, one that expired by itself is unread (recommended), so the badge means "you may not have seen this". The alternative counts every toast as read once it has shown.
3. **Notices announce themselves with at most one toast per start** (recommended), none for each notice. The alternative is no toast at all, only the badge.
4. **The Vault review is one notice that opens one "To review" section** that the Vault's owner adds (recommended), rather than a notice per kind of problem, each with its own filter chip.
5. **OS notifications for agent events are left out of the first build** (recommended) and can join through `source` later.
6. **The history is on by default**, with a setting to turn it off and a Clear, and it never leaves the computer (recommended). The alternative is off until the person turns it on.
7. **Dismissing a notice means never again for what it named** (recommended); new things raise a new notice. The alternative is a reminder every 30 days.

## Appendix A. Every toast today

Read from `main` on 2026-12-17. 97 distinct toasts raised from about 60 files, through `pushNotification` directly and through wrappers (a sender's own `notify`, `tell`, `toast`, `notifyDrop`, the status bar's viewing notices, chat's `showToast`), and 3 flash errors in a store of their own (`recycle.ts`: cannot reload; `tabcontent.tsx`: a tab will not close; `close-with-log.ts`). A few facts about the store that the rules below rest on:

- A toast with action buttons never expires unless its sender sets `expiresWithActions` (`toast-live.ts`): about 10 of the toasts below stay until closed for that reason, not by choice. They are long-lived rows by construction.
- A toast that is `persistent` needs an id; 9 are.
- Only three senders use `onClose` (the incident toast, the attention toast, the fork-slug notice).
- The toast carries whatever its sender wrote: error text, file names, an agent's name, and in one case the person's own chat message (the chat preview). Section 4's rule is that a toast is plain words and never a secret; the chat preview is the one place where it is the person's own text, so it is kept out of the history (below).

**The policy for what is recorded** (the default is "kept"; a sender marks the rest `history: false`):
1. **Kept:** every error and warning; every notice about something that happened without the person's click (an agent changed a shortcut, a device began watching, a layout was restored, an update, an incident, a background audit); the result of a long action (an install).
2. **Not kept:** progress and "starting" toasts that are removed when the work ends; a confirmation of the person's own click that says nothing they did not just see (copied, saved, pinned, hidden, "moved", "done" after a shutdown they asked for, an undo's result); the attention toast (the summary keeps the row); a toast that only repeats a state another item keeps live; the chat preview.

| Area | Toasts (as numbered in the read) | Says | Buttons | Recorded |
|---|---|---|---|---|
| **Agents: failures** | 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, 15, 18, 21 (14) | an agent could not be deleted, moved, opened, installed, forked, switched; a paste or a sandbox step failed | none | all kept (errors and warnings) |
| **Agents: results** | 3, 7, 11, 16, 17 (5) | moved or brought back; account switch done or partly failed; installed; session restored; files not attached | none | 7, 11, 16 (partial), 17 kept; 3 not (the person's own click) |
| **Agents: shutdown** | 19, 20 (done); 22, 23, 24, 27 (progress, nothing to do); 25 (some not shut down); 26 (confirm); 28 (agents keep running) | the "keeps running" family, one id replaced in place | Retry (25), Shutdown and Keep (26), Open agent and Shutdown (28) | 25 and 28 kept (28 with the durable "go to agent"); 19, 20, 22, 23, 24, 26, 27 not |
| **Agents: opening** | 29 (starting, persistent, removed when it answers); 30 (slow) | an agent open is still going | none | neither (progress) |
| **Notices raised by the app** | 31 (a pane an agent opened); 32, 33 (a device is watching or driving); 34 (an agent changed shortcuts); 37 (an agent changed zoom) | something happened that the person did not do | Show (31, 34), Undo (34, 37) | all kept; Show is durable while the pane exists, Undo never |
| **Undo results** | 35, 36, 38 | an undo was done or refused | none | not kept |
| **Chat** | 39 (a message or @mention while the chat is out of view); 40 (attachment refused) | the person's chat text (39) | Open (39) | 39 not kept (chat's own list and the chat item keep it); 40 kept |
| **Updates and start** | 41 (Store update applied); 42 (not installed, persistent); 43 (background audit summary, persistent); 44, 45 (restore of another build's layout); 46 (offer to restore, persistent, 14 days); 47 (outdated agent ids at start, persistent) | the start's own things | Restore, Not now (46); Open settings, Don't show again (47) | all kept; 46 and 47 are the natural first users of durable actions ("open-settings", the restore) |
| **Voice, devices, Google, sign-in, tmux, workspace, pins** | 48 (voice input); 49 (device paired); 50 (Google); 51 (a sign-in code or link, persistent); 52 (tmux); 53 (workspace restored from a copy); 54 (pin or unpin) | what the app did or could not do | Open (51) | 48, 49, 50, 52, 53 kept; 51 not (the code expires; its row would hold a dead link); 54 not |
| **Links and deep links** | 55, 56, 57 | a link or deep link was refused or could not open | none | kept |
| **Incidents** | 58 | a crash, restart or service stop (persistent, one per incident, its X acknowledges the host's records) | none | kept, with the durable "open Recent incidents" |
| **Panes, tabs, windows, workspaces** | 59, 60, 61, 62, 63, 64 (about 9 texts), 66, 67, 68, 70, 72, 73, 74 | a rename, new tab, close, window, workspace, reveal or open failed or was refused | none | all kept; 64's confirmations of the person's own click (renamed, deleted, exported) not |
| **Panes, tabs, windows, workspaces: with buttons** | 65 (widget hidden); 69, 71 (a pane moved or opened elsewhere, persistent) | the person can Show or Undo | Undo (65), Show (69, 71) | 65 not; 69 and 71 kept (Show is durable while the pane exists) |
| **Attention** | 75 (one needs you), 76 (several) | who waits on the person | Go to agent, up to 5 | **not kept**; the summary keeps the row, `onClose` dismisses |
| **Files, editor, media, browser, terminal** | 77, 78 (4 texts), 79, 80, 81, 82, 86, 87, 88, 89, 90, 91, 92, 93, 94, 96 | a drop, a paste, a copy, an open, a file operation or a viewer failed or was done | none | failures and warnings kept; the "copied" confirmations of 78 not |
| **Media copy and paste progress** | 83, 84 (copied, 2.5 s); 85 (path copy failed); 95 (large paste sent, removed when done) | | none | 85 kept; 83, 84, 95 not |
| **Widgets** | 97 (a sandboxed widget's own notice) | the widget's words, in its package name | none | kept, source `widget`; never a durable action (a widget cannot name a place) |
| **Flash errors** | recycle, tab close, close with log | an error, 8 to 10 s | none | kept as errors |

Counts by the policy: 22 of the 97 are not kept and the rest are; about a dozen of those could carry a durable action (mostly "show the pane", "open settings" and "open Recent incidents").

**Buttons that still mean something minutes later** (these are the ones that get a durable action): chat Open (not recorded, so moot), fork-slug Open settings, the restore offer's Restore (valid 14 days), the Store notice, keybinding Show, keeps-running Open agent, the reveal Show buttons while the pane exists, Recent incidents. **Buttons that only mean something at the moment** (these keep their words and lose the button): every Undo (zoom, shortcuts, widget bar), Retry and the confirm's Shutdown and Keep (they act on what was on screen), the sign-in link's Open (the code expires), the attention toast's Go to (the list moves), the agent-opened Show (the pane may be gone).

**Senders that already keep their own list** (the row is a pointer to it, not a second copy): the attention toast (`attention-list.ts`, the summary), incidents (the host's record and `RecentIncidents`), viewing notices (`ViewingStatus`), chat (`ChatStatus` and the chat rail), keeps-running (the My Agents list), the restore offer (the server's layout list), fork-slug (the server setting and the Agents settings section), the Store update (its status state), the background audit (the server's audit log).
