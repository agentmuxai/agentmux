# Connectors: one AgentMux tile

**Status:** implemented in PR #11782 (§1 to §4 and §6). Approved 2026-12-28 with the name "AgentMux".
**Area:** connectors
Extends `SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27.md`, which left the AgentMux card as it was (its §5).

## 1. The rule

AgentMux is a vendor like any other: one tile, named **AgentMux**, that opens the way the Google tile does. Inside are rows for what an AgentMux account gives, then the account. Today the card is named "AgentMux Cloud" and holds only the sign-in.

"AgentMux Cloud" stays the name of the services, so the tile's line and the sign-in use it.

## 2. What exists today

| Offer | Uses the Cloud sign-in | Where a person manages it |
|---|---|---|
| Messages between your computers and the Cloud | Yes | Settings › Devices |
| GitHub through AgentMux's GitHub App | Yes | The GitHub tile |
| Assistants (Claude, ChatGPT and others connected to your AgentMux) | Yes | The Assistants section |

Shared Kanban boards and browser access to this computer also use the sign-in. Each is set up where it is used, and has no row here.

## 3. The tile

**Closed.**

| Case | Line | Control |
|---|---|---|
| Signed out | "Your AgentMux Cloud account" | "+" |
| Signed in | "Connected · me@example.com" | chevron |
| Needs sign-in again | "Needs sign-in again · me@example.com" | Reconnect |
| Keyring locked | "Keyring locked · me@example.com" | Unlock |
| A workspace that gets its account from the Cloud | "From this workspace" | chevron |

**A click on the signed-out tile** opens the sign-in panel that exists today, with its choices. There is more than one way in, so nothing starts by itself (§3 of the one-tile spec).

**Open**, two groups, as in the Google tile:

1. **Services.** One row each, with a state and one button.
2. **Account.** One line: the address, its state, **Details** (which gateway, when the sign-in ends), and **Sign out**.

| Row | Signed in | Needs sign-in again | Button | Opened row |
|---|---|---|---|---|
| Messages | "On", or "Reconnecting" | "Needs sign-in again" | Manage (Settings › Devices) | What is delivered through the Cloud, and that LAN delivery needs no account |
| GitHub | "On for 2 accounts", or "Off" | "Needs sign-in again" | Open (the GitHub tile) | That agents act as AgentMux's App, on the repositories you choose |
| Assistants | "Claude, ChatGPT", or "None connected" | "Needs sign-in again" | Open (the Assistants section) | What a connected assistant can do |

The App stays in the GitHub tile and Assistants stays a section: the rows state and point, and nothing is set up twice.

## 4. One sign-in, several rows

No row has its own sign-in. When the sign-in lapses, every row says "Needs sign-in again", and any row's button, like the tile's Reconnect, starts the one sign-in (the rows' buttons read "Sign in" until then). When it succeeds, all rows update together. Sign out is on the account line only, and says what stops: messages, GitHub access for agents, and assistants.

A sign-in needs doing again only when it can no longer work: it was refused, by the status or by message delivery. An access token that has merely expired renews itself; the tile stays connected and Messages says "Reconnecting".

The account line shows the same state as the rows, its dot and word included: a lapsed or locked sign-in never keeps the signed-in dot.

| Case | Rows | Account line |
|---|---|---|
| Signed out | None: the tile opens the sign-in panel | None |
| Signed in | As in §3 | Signed-in dot |
| Needs sign-in again | Each says so | Warning dot, "Needs sign-in again" |
| Keyring locked | Each says "Keyring locked" | Locked dot, "Keyring locked", and the one Unlock |
| Workspace account | Messages and Assistants say they are not available here, with no button; GitHub shows what the workspace has | No Sign out |

## 5. Pull request review

The tile has no row for it. A later change may add one once the app can know that an account has it, so there is never a row whose state is a guess.

## 6. Links, filter, narrow panes

- A link to `connectors:card` `agentmux` opens the tile. Signed out, it opens the sign-in panel and starts nothing.
- The filter finds the tile by "AgentMux", "Cloud", "messages", "GitHub", "assistants" and the account's address.
- Narrow panes follow the Google tile: the state goes under the row's name, the button stays at the right, and a long address is shortened with the whole of it in its tooltip.

## 7. Build

Frontend only, one pull request, for §1 to §4 and §6:

- `connectors/connector-entries.ts`: the name, the lines of §3, the filter words.
- `connectors/agentmux-details.tsx`: the rows and the account line, sharing the Google tile's row layout.
- `accounts/AgentMuxConnectPanel.tsx`: stays the sign-in; the connected view moves to the account line.
- `i18n/locales/en.json`: the new words.

Tests: each case of §3 and §4; the account line's dot and word match the rows' when the sign-in has lapsed and when the keyring is locked; each row's button leads where the table says; one sign-in updates every row; the old link and the filter; no row for review. Looked at on Windows, macOS and Linux. Fixtures and pictures use made-up accounts and "Agent A".
