# Spec: The Vault pane is easy to scan: colour, only the essentials on a row, the rest in an instant panel, and a changes strip nobody misses

**Task:** #49315 (the build is #49316). **Author:** Agent2-6@narko. **Date:** 2026-12-05.
**Status:** active. Approved 2026-12-05 with every recommended answer in section 9; built in four PRs (section 5): PR 1 (the strip) is open as #9185, PR 2 (kind chips and status pills), PR 3 (the panel and the slimmer row) and PR 4 (the card in the asking pane) follow.
Written against `origin/main` at `60c8285558` (frontend code read from that commit).
Mock-ups: `docs/specs/mockups/vault-readability/` (rendered HTML, not the app; section 8).

## 1. The ask, in one paragraph

The operator looked at the Vault pane and found it hard to read: a long, flat list where every entry looks the same.
They want more colour, only the essential facts on each entry with the rest in a panel that opens at once, and they
asked for the design to be checked against what current password managers and secret vaults do. A second problem
came up in the same look: the strip that says an agent changed something was missed until it was pointed out.

Two rules do not change and are repeated in every section that could touch them: **no secret value ever appears in
the panel or on a row**, and **what Reveal, Copy and Export show and ask is unchanged.**

## 2. What the pane does today (read at `60c8285558`)

- **A row** is a table row with six cells (`vault-entries.tsx`): label + a monospace id + a "Changed by <agent>" or
  "New" pill + a Default pill (cards) + linked badges; below it every standing grant as a line of chips with a × each
  ("Agents may fill it on …", "Agents may run commands with it: …", sign-in, setting and share lines); the kind
  (only where a section holds several); the plain details joined by "·", the Vault name, an expiry line, the machine-copy
  line and the linked line; the masked tail (`•••• 1234`); the "changed" age; and four to seven icon buttons (Show or
  Copy, Change, Move, Share, History, Earlier values, Delete). In the operator's case that is four to six text lines per
  entry.
- **Colour** today is the section's: five hues (`--vault-type-*` in `vault-view.scss`, taken from the app's
  `--process-kind-*`, which come from the theme's `--term-*` palette), on the section's border and head dot. Inside a
  section every row is the same colour and weight. Status colour is one line of text: the expiry line turns warning
  at 14 days or fewer, and an expired card gets an error pill.
- **The strip** (`vault-changes.tsx`) is one line with the same border and background as everything else
  ("2 changes by agents since you last looked." and a Review button). The list is behind Review, and *Seen all* only
  appears once Review is open. A proposal (an agent asks to change where a login is offered) and a plain change
  look alike until opened; a proposal is only marked by a 3 px accent edge inside the opened list. A row's own mark
  (`markOf`) skips proposals, so the entry a proposal is about shows nothing.
- **Where a proposal can be answered** is only that strip. The pane that asked (the agent's own pane) shows a card
  for a *use* request or a *request for a new entry* (`vault-request-cards.tsx`, docked above the composer) but not for
  a proposal, and a proposal records the agent but not the pane that asked (`ProposalInfo`, `Proposal` in
  `vault_changes.rs` have no pane field). A sign-in that waits on a proposal therefore waits on a line the person has
  no reason to look at.
- Available and useful: `VaultEntryInfo` already carries `created_at`, `updated_at`, `last_used_at`, `versions`,
  `grants`, `tail`, `fields` and the copy checks, so the panel needs no new data for most of what moves into it.
  Hover and popover primitives exist: `AnchoredPopover` (follows chrome zoom, cuts the airspace over native panes,
  dismisses on Esc or an outside press) and the instant tooltip (`tooltip.tsx`, `immediate`; 40 ms show and 100 ms
  linger by default), but the instant tooltip is `passive` or non-interactive, so a panel with buttons in it needs the
  `AnchoredPopover` and its own hover rules (§4.2).

## 3. Research: how others lay out an entry list and an entry

Method: vendor help pages, open-source code (Bitwarden, KeePassXC, Infisical, HashiCorp Vault's UI) and the W3C
pages. Where a claim comes from a search summary, a third-party page or a forum post it is marked *(secondary)* or
*(hearsay)*; where a vendor page names no colours or row anatomy it says "not verified". Several vendors' row looks are
only visible in screenshots, which were not inspected.

| Product | The row shows | Moved off the row | Colour | Pending or alert |
|---|---|---|---|---|
| 1Password 8 | icon, title, one subtitle (username). [sidebar](https://support.1password.com/sidebar/), release notes *(secondary)* | vaults, tags, Archive in the sidebar; account and vault in the detail header | not verified | Watchtower dashboard (shown only when non-empty); an alert banner inside the flagged item with actions. [watchtower](https://support.1password.com/watchtower/) |
| Bitwarden | checkbox, icon, name, muted subtitle (username, or card brand and last four), org and collection badges. [row source](https://raw.githubusercontent.com/bitwarden/clients/main/apps/web/src/app/vault/components/vault-items/vault-cipher-row.component.html) | launch and quick-copy buttons only on row hover or keyboard focus; the rest in an options menu | colour only in the org and collection badges | seven reports; a "review at-risk passwords" banner; "Change now" inside an item. [reports](https://bitwarden.com/help/reports/) |
| Proton Pass | not verified | Pass Monitor is a side-panel entry whose categories list the affected logins. [help](https://proton.me/support/how-to-use-pass-monitor) | the person picks a colour and icon per vault. [vault](https://proton.me/support/pass-vault) | "exclude from monitoring" in the item's menu |
| Apple Passwords | not verified (three panes: types, list, detail) | a password is revealed on hover; editing behind an Edit button. [guide](https://support.apple.com/guide/passwords/the-passwords-app-mchl901b1b95/mac) | not verified | a Security sidebar entry; the item shows the message and Change Password; Hide dismisses it. [recommendations](https://support.apple.com/guide/passwords/recommendations-mchl506a0d14/mac) |
| Dashlane | sortable name and last-used columns *(secondary)* | Password Health is a separate page. [health](https://support.dashlane.com/hc/en-us/articles/202699411-Password-Health) *(secondary)* | not verified | a score and filters (compromised, reused, weak); an item can be excluded |
| KeePassXC | default columns Title, Username, URL, Notes, Modified, attachment, TOTP; the code says "reduce number of columns shown by default". [EntryView.cpp](https://raw.githubusercontent.com/keepassxreboot/keepassxc/develop/src/gui/entry/EntryView.cpp) | password, expires, created, strength and colour are hidden columns; a hideable preview panel shows the entry | a user-chosen colour per entry; the strength icon changes shape as well as colour and has a tooltip with the reason; expired entries are struck through. [EntryModel.cpp](https://raw.githubusercontent.com/keepassxreboot/keepassxc/develop/src/gui/entry/EntryModel.cpp) | expired and soon-expiring entries are listed after unlock *(secondary)* |
| Doppler | not verified | values masked, revealed on click; history under "…"; a reminder clock appears on hover. [secrets](https://docs.doppler.com/docs/secrets) | a yellow reminder clock, a red box for missing secrets | an "Action Required" section. [secrets](https://docs.doppler.com/docs/secrets) |
| Infisical (open-source PRs; the released UI may differ) | row-state badges, each with a tooltip: Draft, Edited, Deleted, In review, New. [PR 9643](https://github.com/Infisical/infisical/pull/9643) | the comment, tags, reminder and metadata menu appear on row hover or focus | tone-named badges with text; the PR **removed** a tinted pending row because it "read as selected" | one quiet line above the table with counts and a Review link, dismissible for the session, plus a count on the sidebar's Approvals link. [PR 9790](https://github.com/Infisical/infisical/pull/9790) |
| HashiCorp Vault UI (from source) | list view not verified; a secret page has a path header, masked and copyable values | version dropdown and a UI/JSON/YAML toggle in the toolbar | not verified | deleted or destroyed state is text and a time in the version row. [details.hbs](https://raw.githubusercontent.com/hashicorp/vault/main/ui/lib/kv/addon/components/page/secret/details.hbs) |

Guidance that binds the build:

- **WCAG 1.4.13** (content on hover or focus): dismissible with Esc, hoverable and persistent. Native `title`
  tooltips are exempt, a custom panel is not. [W3C](https://www.w3.org/WAI/WCAG22/Understanding/content-on-hover-or-focus.html)
- **APG tooltip pattern**: a tooltip takes no focus, so it cannot hold buttons; APG's suggestion for a hover popup with
  focusable content is a non-modal dialog. [APG](https://www.w3.org/WAI/ARIA/apg/patterns/tooltip/)
- **WCAG 1.4.1**: colour is never the only cue. **1.4.11**: meaningful graphics and component states need 3:1 against
  what they sit on; text follows 1.4.3 (4.5:1). [use of colour](https://www.w3.org/WAI/WCAG22/Understanding/use-of-color.html), [non-text contrast](https://www.w3.org/WAI/WCAG22/Understanding/non-text-contrast.html)

What the products agree on, and what this spec takes from it:

1. **A row is an icon, a title and one muted subtitle.** KeePassXC trims its default columns on purpose. *Taken:* §4.1.
2. **Secondary actions appear on hover and on keyboard focus** (Bitwarden, Infisical), the same trigger for both.
   *Taken:* §4.2.
3. **Health and alerts live in one central place plus the affected item**, not as a colour on every row (Watchtower,
   Bitwarden reports, Pass Monitor, Dashlane, Apple Security). *Taken:* the strip is that place; the affected row
   carries one pill (§4.4).
4. **A row that does carry status uses a labelled badge or an icon whose shape changes, with a tooltip**
   (Infisical, KeePassXC); expiry is strikethrough in KeePassXC, not colour alone. *Taken:* every status is an icon
   plus a word (§4.3).
5. **Pending approvals are one quiet count line plus a nav count, and a pending row is not tinted** because a tint reads
   as selected (Infisical). *Taken, with one change:* ours is louder than a quiet line, because the quiet line is
   exactly what was missed; but a row is not tinted (§4.3, §4.4).
6. **Colour in these products mostly says identity (a vault, an entry the person coloured), not status.** *Taken:* the
   kind colour is identity on a chip, never a status (§4.3).
7. **Alerts can be dismissed or excluded** (Apple Hide, Proton and Dashlane exclude); an alert that cannot be
   dismissed is complained about (Bitwarden, *hearsay*). *Taken:* every strip item has Seen or Dismiss, and the strip
   is gone when empty.

Not verified (do not build on it): 1Password, Proton and Apple row anatomy; any colour meaning for 1Password,
Bitwarden, Apple, Dashlane, Doppler and HashiCorp Vault; Dashlane's columns (secondary only).

## 4. The design

### 4.1 What a row shows (and nothing else)

One row, two lines, the same shape for every kind:

```
[kind chip]  Label  [status pills…]                         •••• 1234   🤖 3   [◉ Show] [✎ Change] [ⓘ]
             subtitle (the account or site)
```

- **Kind chip**: a 30 px rounded square in the kind's colour with the kind's icon (§4.3). It says the type before the
  person reads a word.
- **Label**: the entry's label, 14 px, semibold, main text colour. Never coloured by kind.
- **Subtitle**: one line, secondary text colour, ellipsis at the end, built from plain fields by kind:

| Kind | Subtitle |
|---|---|
| login | `username · site host` |
| API key or token | `service · ENV_NAME` |
| payment card | `Brand · owner · exp MM/YY` |
| bank account | `bank · owner` |
| Social Security number, ITIN, taxpayer ID, EIN, date of birth | `owner · the kind's name` |
| passport, driver's licence, other ID | `owner · issued by` |
| secret note | `Secret note` |

- **Masked tail**: monospace, tertiary colour, `•••• 1234` as today (a linked entry shows "no value" as today).
- **Agents count**: a small robot icon and a number, shown only when the entry has standing grants (fill, command,
  sign-in, setting or share grants, counted together). It is the one place a standing permission shows on the row, so
  a person scanning the list can see which entries agents may use without asking. The detail of each grant moves to the
  panel (§4.2).
- **Status pills** (at most two on the row, the rest as "+N" that opens the panel; order below is the priority):

| Pill | When | Tone |
|---|---|---|
| ▲ Proposal waiting | an agent's proposal on this entry is waiting for the person | warning |
| ✕ Expired | the entry's expiry has passed | error |
| ◷ Expires in N days | 14 days or fewer (the existing warning line) | warning |
| ◷ Expires in N days | 15 to 30 days (the existing "expiring soon" filter) | muted |
| ● New / Changed by <agent> | an agent added or changed it and the person has not looked (today's mark) | info |
| Machine copy differs | the copy check found the machine copy different from the value (when `copies_checked` or `source_checked` says so; the build reads which states exist) | warning |
| Unused | never used and made more than 30 days ago, or last used more than 90 days ago (a question for the operator, §9) | muted |
| Default, Linked, Backed | as today | muted |

- **Buttons**: **Show or Copy** and **Change** stay on the row, because they are what a person does all day; the
  **Details** button (ⓘ) opens the panel. Move, Share, History, Earlier values, Check copy and Delete go to the panel's
  footer (§4.2).
- **Moved off the row** (all into the panel): the id, the Vault name, every date, the full expiry date, the grants as
  named chips with their revoke ×, shares, the machine-copy line, the linked line, the browser profile, the tags and
  the notes.

In the mock-ups a row with standing grants is about 52 px high where today's is 90 to 150 px (§8; measured on the
mock-ups, not on the app).

### 4.2 The details panel: opens at once, pinned by a click

**What it holds** (plain fields and metadata only; no value, no part of a value beyond the tail the row already shows):
title and kind; the id (monospace, with a Copy id button); the Vault; created, changed (when and by whom: you or an
agent) and last used (when and by whom); the full expiry date; the list of standing grants, by kind, each with its
revoke ×, exactly as today's `EntryGrants` and `EntryShares` (the same components, moved); the machine-copy line with
its Check button; the linked line; the browser profile; tags; the Notes field, clamped to three lines with the rest on
a click. The footer holds History, Earlier values (when versions exist), Move, Share (when allowed) and Delete. Delete
keeps its existing confirm.

**When it opens.**

- *Pointer*: on entering the label-and-subtitle block or the Details button, in the same frame (no delay), as the
  existing `immediate` tooltip does. It does not open while the primary button is held or a drag is in progress, nor
  within about 120 ms of a wheel scroll, so a list sliding under a still pointer does not open a panel per row (the
  `hoverPanelMayOpen` and `isPrimaryButtonDown` checks already exist; the scroll guard is new and its number is a guess
  the build measures).
- *Keyboard*: moving focus onto the Details button (focus-visible) shows the panel, as the pointer would. **Enter or
  Space pins it** and moves focus to the panel's first control; **Esc closes it and returns focus to the button.**
- *Touch*: a tap pins it.

**How it stays and goes (WCAG 1.4.13).** Hoverable: it stays open while the pointer is over the trigger *or* the
panel, and closes about 100 ms after the pointer has left both (`HIDE_DELAY_MS`), so the gap between the two does not
close it. Persistent: a click on the trigger pins it, and a pinned panel stays until Esc, a press outside it, or
another entry's panel opening (only one panel is open at a time, `tooltip-timing.ts`). Dismissible: Esc always works.

**Accessibility.** The trigger is a real button: name "Details of <label>", `aria-expanded`, `aria-controls`. The
panel is a non-modal `role="dialog"` named by the entry's label, not a tooltip, because it has buttons (APG). The
row's accessible name is its label, kind, subtitle and pills read in text, so a screen reader does not depend on the
panel. Every control in the panel has the same keyboard path as the mouse path: nothing is hover-only.

**Placement.** Rendered through `AnchoredPopover` (zoom-correct, native-pane airspace) and kept inside the Vault pane
(`containWithin`), which matters at 200% zoom (the 200% mock-up shows it overflowing the narrow pane without that).
No animation.

**Not verified, to settle in the build's first PR:** that the portal-rendered panel can take focus on a pin and give it
back cleanly with the tab order a screen reader expects (`AnchoredPopover` documents positioning and dismissal, not
focus handoff); and how a panel opened from a row behaves while its row is re-rendered by a store update.

### 4.3 Colour

**Kind colour (identity)** reuses the five hues the pane already uses for its sections, so a row and its section
agree and no new palette is introduced:

| Kind | Hue token (today's) | Icon (from the app's set; names marked * are to confirm) |
|---|---|---|
| SSN, ITIN, taxpayer ID, EIN, date of birth, passport, driver's licence, other ID | `--vault-type-personal` (cyan) | `id-card`; `hashtag`*; `cake-candles`*; `passport`*; `address-card`* |
| payment card, bank account | `--vault-type-cards` (yellow) | `credit-card`; `building-columns`* |
| API key or token | `--vault-type-api-keys` (magenta) | `key` |
| login | `--vault-type-logins` (blue) | `right-to-bracket` |
| secret note | `--vault-type-notes` (green) | `note-sticky` |

The chip is the hue at 20% over the surface, a 55% border, and a glyph mixed 70% toward the main text colour
(`color-mix`, as the status washes already are). Thirteen kinds with five hues is on purpose: more hues would collide
with the status colours below and with each other on the 24 Omarchy palettes, and the **icon** tells the kinds in a
section apart.

**Status colour** uses only the theme's semantic tokens: `--success-text-color`, `--warning-text-color`,
`--error-text-color` for text (the repository already tests that these pass 4.5:1 on every theme's surface and on
their own 12% wash, `status-text.test.ts`), `--*-bg` and `--*-line` for the pill's wash and border, and `--accent-color`
for info. No hard-coded colour anywhere.

**Rules that keep the two from fighting.**

1. **Kind colour appears only on the chip and the section's own border and dot. Status colour appears only in pills and
   in the strip.** They never share a shape.
2. **Every status is an icon and a word** (▲ Proposal waiting, ✕ Expired, ◷ Expires in 9 days), never a bare colour,
   so it reads in greyscale and for a colour-blind person.
3. **A row is never tinted for status** (Infisical removed this because it reads as selected). The only row-level
   change is the hover wash.
4. **Collisions are real and accepted, handled by rule 2.** On `omarchy-anduril-bluechip` the warning colour, the
   yellow terminal colour and the success green are close or identical (`#ba9f80` for both warning and yellow); the
   Omarchy mock-up shows a card chip and a warning pill in the same beige, told apart by their shape and their words.
5. **Label and subtitle text stay in main and secondary text colours.** Kind colours are never used for text: the
   terminal palette is not guaranteed 4.5:1.

**Themes.** The same rules on every theme with no per-theme code: the default dark and light, the other bundled themes,
and the 24 Omarchy palettes. A new vitest reads each theme's tokens the way `status-text.test.ts` does and checks, for
every kind: the chip glyph against the chip's own fill is at least 3:1 (1.4.11); the chip's fill and border against the
row surface are distinguishable (the chip is identity, the glyph carries the meaning); and for every pill the text
against its wash is at least 4.5:1. A theme that fails names the kind and the token in the test's message.

### 4.4 The changes strip

**What changes.**

- **It is visible whenever anything waits, in a tone that says how urgent.** *Needs your answer* (proposals) is a
  warning-tone band with a count badge; *changes by agents* alone is an info-tone band with its own count badge. Today
  it is neutral for both.
- **Proposals come first, are always expanded, and carry their own Accept and Dismiss**, with the change shown as
  `current → proposed` (both are in `ProposalInfo`) and the agent's reason quoted below, as today. Oldest first (the
  one an agent has waited longest for). Accept is the primary button. With more than two proposals the strip shows two
  and "Show N more", and the strip never takes more than about 40% of the pane's height (it scrolls inside).
- **Plain changes stay behind Review**, collapsed by default (they need no decision), but **Seen all is on the bar**, not
  hidden until Review is opened.
- **Words that count.** "1 needs your answer" and "2 changes by agents", each with a number badge, replace "N changes
  by agents since you last looked".
- **A row says it too.** An entry with a waiting proposal gets the ▲ Proposal waiting pill (today a proposal's entry
  shows nothing), and each strip item's entry name is a link that scrolls to and outlines its row for one second (no
  animation under reduced motion).
- **The agent's words are still text.** Agent-written reasons and values are shown as quoted text, clipped, never as
  markup, and decide nothing: Accept and Dismiss are the person's own actions, as the strip's spec already says.

### 4.5 A proposal also shows in the pane that asked

The case behind this: an agent's proposal to change where a login is offered sat in the strip while the agent's
sign-in waited on it, and the person had no reason to look at the strip.

- A waiting proposal shows as a **card in the asking agent's own pane**, docked above the composer like a use request,
  with Accept and Dismiss, drawn from srv's record (never from the transcript), `operatorOnly`, with the agent's text
  clipped (`CLIP`) as the other request cards do. If that pane is not on screen the strip is still where it is answered.
- This needs **srv to record the pane that made the proposal**. Verified: `Proposal` and `ProposalInfo` have no pane
  field. **Not verified:** whether the update call that makes a proposal carries the asking pane the way a use request
  does; the build's PR 3 begins by checking. If it cannot be known, the fallback is the strip plus the tab badge below,
  and the spec for the card is dropped, not guessed.
- The Vault pane's tab shows the number of waiting proposals as a badge. I found no attention event raised for a
  proposal in the Vault's srv code (the one `Asking` use is for use requests); the build confirms and adds one if
  missing, so the tab, the status bar summary and a notification can say it.

### 4.6 Widths and zoom

The pane keeps its three layouts (`@container vault`: wide, middle, narrow) but with the same content in each.
Wide and middle: one row as in §4.1. Narrow (about 36 em or less, which is where the pane lands at 200% chrome zoom):
the chip and the label/subtitle stay on the first line and the tail, the agents count and the buttons wrap to a
second line (mock-up `after-dark-200.png`). Nothing needs a sideways scroll; the strip's buttons wrap.

### 4.7 What does not change

Values are never shown on a row or in the panel. Show, Copy and Export keep their own confirmation, their pass and
their activity record. The data, the RPC and srv are untouched except §4.5's pane field. The section order, the filter,
the Expiring soon switch, Kept by AgentMux and Activity are as they are. No window modal is added: the panel is
inside the pane, and a delete confirm is the existing pane confirm.

## 5. Cost and order, smallest visible win first

| PR | What | Changes | Size |
|---|---|---|---|
| 1 | **The strip**: tones, count badges, proposals first and expanded with Accept and Dismiss, Seen all on the bar, the ▲ pill on a row, click-to-row. Nothing is taken off any row yet. | frontend only: `vault-changes.tsx`, `vault-view.scss`, strings, tests | small |
| 2 | **Kind chips and status pills** on the existing rows (added, nothing removed), the contrast test across every theme, the Omarchy and light checks. | frontend: `vault-entries.tsx`, a small `vault-kind-style.ts`, scss, the theme test | small to medium |
| 3 | **The panel and the slim row**: the panel (instant, pinned, keyboard and screen reader), the moves of grants, id, dates and the secondary buttons into it, the subtitle by kind, the agents count. | frontend; reuses `AnchoredPopover`, `EntryGrants`, `EntryShares` | medium to large |
| 4 | **The pane card and tab badge for a proposal.** | srv records the pane (a column on the proposals table and the type regenerated), frontend card and badge | medium; depends on §4.5's check |

PR 1 and PR 2 each remove nothing a person relies on, so either can ship alone. PR 3 is the one that changes where
the grants and the delete button live; it is the one to check on macOS and Linux and at 200% before merge (the
standing visual-change rule: a look check on both platforms with screenshots in the PR).

## 6. Tests the build adds

- **Rows by kind**: a table test over every kind that the subtitle, chip icon and pills come out as §4.1 says, and that
  no value or part appears in the row or the panel (the same shape of test the Vault's export and reveal use).
- **Pills**: expired, expiring (14 and 30 day edges), proposal, new, changed, unused, machine-copy-differs, and the
  "two on the row and +N" cut.
- **Theme contrast**: §4.3's test over every bundled theme.
- **Panel behaviour** (DOM tests): opens on pointer enter and on focus; stays while the pointer moves from trigger to
  panel; closes about 100 ms after it leaves both; Esc closes and returns focus; click pins; outside press unpins;
  only one open; no open while a button is held or within the scroll guard; the revoke × inside it still revokes.
- **Strip**: proposals first and expanded; Accept and Dismiss carry the shown proposal's time (the existing
  stale-replacement guard stays); Seen all on the bar; the badge counts; the row pill appears and clears.
- **Accessibility**: the trigger's name and `aria-expanded`; the panel's role and name; no hover-only control;
  `prefers-reduced-motion` has no animation.
- **PR 4 (srv)**: a proposal records the asking pane; a card appears for that pane only; clipped text.

## 7. What could go wrong

- **Colour and status colliding on some theme** (§4.3 rule 4). The icon-and-word rule is the guard, and the theme test
  shows the numbers for every palette.
- **The row hides standing grants behind the panel.** A person can no longer revoke a grant in one click from the row.
  The agents count keeps the fact visible and the panel is one hover or one Enter away; this is a trade, and §9's first
  question lets the operator keep any button on the row.
- **Hover noise while scrolling the list.** The scroll guard (§4.2) is a guess to measure on a real pane.
- **A long strip eating the pane.** Capped at about 40% of the height and scrolling inside.
- **Focus handoff from a portal panel** (§4.2, not verified).

## 8. Mock-ups

Rendered from `docs/specs/mockups/vault-readability/mockup.html` (fake entries, fake agents, `example.com` addresses; token
values for the two default themes are approximations of `theme.scss`, the Omarchy block is copied from the generated
palette). They are not the app, and they were not looked at on macOS or Linux.

| | 100% | 200% |
|---|---|---|
| Before, dark | `before-dark-100.png` | `before-dark-200.png` |
| Before, light | `before-light-100.png` | |
| After, dark | `after-dark-100.png` | `after-dark-200.png` |
| After, light | `after-light-100.png` | `after-light-200.png` |
| After, an Omarchy palette (`anduril-bluechip`) | `after-omarchy-100.png` | |
| After, the panel open on the entry with a waiting proposal | `after-dark-popover-100.png` | `after-dark-popover-200.png` |

## 9. Questions for the operator, each with a recommendation

1. **Which buttons stay on a row?** Recommended: Show or Copy and Change; Move, Share, History, Earlier values, Check
   copy and Delete in the panel. Alternative: also keep History on the row.
2. **Colour per kind**: keep the five hues the pane has and tell the kinds apart by icon (recommended), or give all
   thirteen kinds their own hue (more colour, but it collides with the status colours on several Omarchy palettes).
3. **"Unused"**: show it as a muted pill when an entry has never been used and is over 30 days old, or last used over
   90 days ago (recommended); or leave unused out of the row and show it only in the panel.
4. **Where the panel opens from**: the label block and the Details button both (recommended), or the Details button only
   (calmer while scrolling, one more target to find).
5. **A proposal card in the asking agent's pane** (§4.5), which needs srv to record the pane: yes (recommended), or leave
   proposals to the strip and the tab badge.
6. **The strip's order and default**: proposals first, oldest first, always open; plain changes collapsed (recommended).
7. **Timing**: PR 1 (the strip) is the smallest visible win and touches no row; it could go first as soon as the
   feature freeze allows. The build's agent starts when the spec is approved.

Agent: Agent2-6@narko
