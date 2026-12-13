# Spec: one "agent can't run" panel in the agent pane

**Status:** **approved** 2026-12-13 — the operator's words, relayed by AgentY: "green light agent cant run". The §6 wording table stands as written and the six decisions in §13 are answered as recommended there. Kanban #49885 is the spec; the build is #49886. This file ships in the build's first PR, named in its commit message.
**Date:** 2026-12-12
**Author:** brann@narko
**Verified against:** `agentmux` `origin/main` @ `b287cbd169` (2026-12-12), by reading the code named in §2 and §10.
**Builds on:** `SPEC_AGENT_FAILURE_RECOVERY_UI_2026_06_16.md` (the failure row), `SPEC_AGENT_PANE_FAILURE_ROW_FOLLOWS_LIVE_STATE_2026_10_29.md` (the verdict), `SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md` (limited / signed_out, the reset, held messages, account episodes), `SPEC_OFFLINE_RESILIENCE_2026_10_20.md` (input held while the API is out), `SPEC_AGENT_PANE_API_KEY_ACCOUNT_SWITCH_2026_11_16.md` (accounts and payers).

---

## 1. The ask

An agent that cannot take a turn for an account or access reason should say so in **one** place, in the agent pane, with one clear title, one plain sentence, one primary action, the rest behind it, and the raw technical reason small. It must be robust (no clipping, no stale state, no flash, no two panels at once, accessible, works with a missing reset time) and responsive (a narrow split pane through a maximized one, at 100%–200% zoom, light and dark, docked and floating).

Today that answer is spread over at least eight components that know different facts, word the same condition differently, and can be on screen together. One of them is the red strip at the bottom of the pane the operator sent a screenshot of: the out-of-quota failure row, with its reset line, the `usage_limit` code in the meta line, "Accounts (switch / upgrade)", "Copy details", "Details" and a close, all in one non-wrapping flex line.

This is polish of an existing surface — no new capability, no new payer, no new flow — so it is in scope during the feature freeze.

## 2. What the pane shows today (inventory)

Every surface below draws a "cannot run" fact today. §9 says what happens to each.

| # | Surface | Where | What it draws | Tone | Actions |
|---|---|---|---|---|---|
| 1 | Failure row — account and route causes (`auth`, `usage_limit`, `route_refused`) | `failure/failure-accessory.ts` → `components/agent-bottom-panels-parts.tsx` (`RecoveryBanners`, `PaneRow`) | The red strip: quota line or class title, `code · signal/exit · retryable` meta, buttons, expandable detail + stderr | error (`auth` never-signed-in is accent blue) | Retry, Login Again / Log in, Login via terminal, Use account… / Use *name* / Connectors → Accounts, Accounts (switch / upgrade), Copy, Details, ✕ |
| 2 | Failure row — other causes | same | Rate limit, overload, network, killed, context too large, max turns, provider setup, no output, deleted, live elsewhere, open in another pane | error / idle (lapsed) | class-specific (Retry, New session, Take over, …) |
| 3 | Synthetic "Not signed in" row | `failure/useAuthHealth.ts`, `failure/synthetic-row.ts` | The same `PaneRow`, raised before a first turn, dismissable per episode | accent blue | Log in / Login via terminal / Connectors → Accounts |
| 4 | In-app sign-in card | `components/AgentDocumentView.tsx` (`AgentAuthPanel`), `components/InAppLoginPanel.tsx` | OAuth URL + Open/Copy, paste-code box, phase line, Cancel, Use terminal instead; an error notice under it | card (accent border) | Cancel, Use terminal instead |
| 5 | Stopped banner | `components/AgentStoppedBanner.tsx` | "this agent is stopped" line + Start; a start refusal under it | accent | Start |
| 6 | Spend card and warning | `components/AgentSpendCard.tsx`, `spend-stopped.ts` | At the daily cap: title, hint, Raise / Reset today / Dismiss. From 80%: one warning line | warning / error | Raise, Reset today, ✕ |
| 7 | API retry row | `components/ApiRetryRow.tsx` | "Can't reach the API. Retrying: attempt 3 of 10, next in 18 s." + Stop | warning | Stop |
| 8 | Held input zone | `offline/HeldInputPanel.tsx`, `offline/offline-input.ts` | The messages typed while the API was out: text, time, Cancel, Send now; then a notice per send/retry | warning / accent | Send now, Cancel, Retry, ✕ |
| 9 | Credentials-revoked chip | `components/AgentCredentialsRevokedChip.tsx` | "account removed" disclosure, which providers, ✕ | error | ✕ |
| 10 | Composer account chip | `components/AgentComposerStrip.tsx` (auth slot) | "Not logged in" / email / pending "a → b" / prep countdown; dot; click = account menu | ok / warn | Switch account, Log in, Sign in with another account…, Switch now |
| 11 | Account availability strip | `view/account-availability/account-availability-strip.tsx` | One row per account episode at the top of the Swarm: "out of quota until …", agents, tasks; move these agents / sign in again | warning | Move these agents…, Move, Cancel, Sign in again |
| 12 | Swarm unavailable chip and line | `swarm/swarm-row-notes.tsx` (`UnavailableChip`), `swarm/swarm-agent-card.tsx`, `components/AgentRuntimeChip.tsx`, `swarm/swarm-stopped-agents.tsx` | "Out of quota · until Sun 7 PM" / "Signed out" / "Can't start" chip; the row line; "N held" | warn / error | row-level |
| 13 | Stream disconnect banner | `components/AgentDisconnectedBanner.tsx` | "the stream dropped <how long> ago" + Reconnect | error | Reconnect |
| 14 | Session notices | `components/AgentSessionNotices.tsx` | interrupted / resume failed / large / archived | varies | varies |
| 15 | Model choice panel | `components/ModelChoicePanel.tsx` | a local model would be replaced by a hosted one: hold the first prompt | info | choose / keep |
| 16 | Route key in the model menu | `components/runtime-dropup-routes.ts`, `components/AgentRuntimeDropup.tsx` | "key missing" on a route row (a chooser, not a status) | muted | pick a route |

The facts behind those surfaces are already derived in one place each:

- `store/agent-unavailable.ts` — `unavailableOfMeta`, `formatResetTime`, chip and line words, tooltip;
- `failure/failure-verdict.ts` — active / healed / lapsed, and which classes are about the account;
- `store/agent-status.ts` — `limited` / `signed_out` in the one status ranking;
- `failure/useAgentFailure.ts` — the row, its verdict, the retry ladder, the reset wake and the one automatic resend;
- `store/agent-runtime.ts` / `types/rpc/AgentRuntime.ts` — srv's state per agent, including `limited`, `signed_out`, `blocked`, `resets_at`, `detail`;
- `store/account-availability.ts` — account episodes and candidates;
- `identity/identity-model.ts` — accounts, labels, `sign_in`, `quota`, and the account cache;
- `spend-stopped.ts` — `agent:spend_today`, `agent:spend_warning`, `agent:spend_stopped`, `agent:context_warning`;
- `offline/offline-input.ts` — whether input is held, and why.

What is wrong today is not missing facts; it is that each surface reads a different subset and renders its own words:

1. **They stack.** A stopped agent whose block still carries `agent:last_failure` shows the stopped banner and the failure row. A route agent at its daily cap shows the spend card and the route-credits or `usage_limit` row. A network failure shows the failure row while the CLI's own retry row counts down. Held input sits beside all of them.
2. **The same condition has four wordings.** "Out of quota until Mon 6 PM" (row line), "Out of quota · until Mon 6 PM" (Swarm chip), "Out of usage until it resets" (runtime chip tooltip), "limited" (My Agents).
3. **The account action is generic.** The row always says "Accounts (switch / upgrade)" and opens Connectors, even when this pane already knows the exact other accounts it could switch to, or knows there are none.
4. **The reset time has no zone and no exact date**, and the "in 2 d" is only in the row line.
5. **The raw code is in the meta line**, beside the title, where it competes with the thing the person needs.
6. **Nothing says how many messages wait** while the agent is unavailable (the Swarm says "N held"; the pane does not).
7. **A row for a cause srv does not track** (`rate_limited`, `overloaded`, `killed`, …) has no live fact to heal it except a completed turn, so it can sit there after the service recovered; only the account causes and `network` are judged against a live fact.
8. **The row's one flex line** wraps buttons at content width, but the body is a small fixed scroller, and at 200% zoom or a 240 px pane the labels and the close crowd each other.

## 3. Scope

**In scope — why this agent cannot take a turn now:**

- no account linked for its provider (opened with none, or the launch flow bailed before a turn);
- signed out / sign-in refused;
- sign-in expired, invalid, or needs re-auth;
- out of quota (a plan window), with or without a known reset; the 5-hour and weekly windows;
- a model route with no credits, or one that refused the request;
- an agent or route daily spend cap reached;
- the model API offline or degraded (and the pane's input held because of it);
- the account was removed from under a running agent;
- the agent was moved to another account by AgentMux (say which, offer Undo);
- the agent was stopped, or a start is refused;
- how many messages are waiting, in the pane and held by AgentMux.

**Out of scope (they keep their present surface, and the panel does not stack with them):**

- a turn that ran and failed for a non-availability cause: `context_exceeded`, `max_turns`, `killed`, `spawn_failure`, `no_output`, `unknown_non_zero`, `agent_deleted`, `live_elsewhere`, `open_in_other_pane` — the existing failure row;
- transient provider throttling (`rate_limited`, `overloaded`, `network`) with its auto-retry ladder — the existing failure row (the panel shows only the *stable* offline state, §6 row 10);
- the stream disconnect (no data is arriving to judge anything), the session notices, the model choice panel, and the route chooser;
- the composer account chip: it stays the always-present selector;
- account-level episodes outside the pane: the Swarm strip stays, but reads the same words.

The test for what belongs here: **"can this agent take a turn right now, and if not, what is the one thing to do?"** A failed turn is a different question ("what happened to that turn?") and keeps its row.

## 4. The model

### 4.1 One module, one component, one projection

New folder `frontend/app/view/agent/unavailable/`:

| File | Role |
|---|---|
| `agent-unavailable.ts` | The pure state model: input type, the union of states, precedence, the wording ids, reset/window/account formatting, `PANEL_DEBOUNCE_MS`. No hooks, no store. |
| `useAgentUnavailable.ts` | Reads the sources, applies the debounce and the dismissal, binds the actions. One hook, called once in `agent-view.tsx`. |
| `AgentUnavailablePanel.tsx` + `.scss` | The panel: presentational, takes one resolved `AgentUnavailableView`. |
| `unavailable-projection.ts` | The same state as a chip / one-line / tooltip for surfaces with no pane (Swarm row, My Agents row, status bar), so they cannot disagree. |
| `agent-unavailable.test.ts`, `useAgentUnavailable.test.ts`, `AgentUnavailablePanel.test.tsx`, `unavailable-projection.test.ts` | The table tests of §11. |

It is **not** a store and **not** block meta: the state is derived on every read, from facts that already exist, so it heals in every window at once (§4.5). The only things it writes are a dismissal and, through existing commands, the action the person chose.

The panel reuses the existing panel pattern and tokens: the same left status border as `PaneRow` (`--error-color` / `--warning-color` / `--accent-color`), the same `Button` / `CloseButton` / `tip` kit, the same summary → actions → expandable-body shape, `--modal-bg-color` for a raised card, and no raw colour. It does not reuse `PaneRow` itself: that primitive is one flexible row (and is used by pins, the failure row, the credentials chip), while this panel needs a grid with a stacked narrow form (§7). Sharing the tokens keeps the look; sharing the component would put the responsive grid into every pin.

### 4.2 Inputs

| Input | Source | Used for |
|---|---|---|
| `failure` (code, title, detail, `resetsAtMs`, `limitWindow`, `turnAttempted`, `at`) | `agent:last_failure` / `agentfailure` event, via `useAgentFailure` | auth, quota, route, network causes |
| `verdict` (active / healed / lapsed) | `failureVerdict` (existing) | never show a healed cause; a lapsed transient is the row's |
| `runtime` (state, `detail`, `resets_at`, `blocked`, `desired`) | `store/agent-runtime.ts` (`agentruntime:changed:<id>`) | signed_out, limited, stopped, blocked, detail code |
| `account` (current id, label, `sign_in`, `quota`, candidates) | `identity/identity-model.ts` + `useAccountEpisodes` | no account, expired, candidates 0/1/N, switch |
| `spend` (`agent:spend_stopped`, `agent:spend_warning`) | `spend-stopped.ts` | daily cap, agent or route scope |
| `apiReachability`, `apiRetry` | `offline/offline-input.ts`, `hooks/useApiRetryState.ts` | offline / degraded / retrying |
| `held` (pane-held count + srv-held count) | `agent:held_input` (pane) and `AgentRuntime.held_for_you` (srv, new, §10) | "N messages waiting" |
| `accountMove` (`from`, `to`, labels, `at`, `by`) | `agent:account_move` block meta (new, §10) | the `moved` notice |
| `credentialsRevoked` | `agentcredentials:revoked:<agent id>` (existing) | account removed |
| `authFlow` (`authUrl`, `launchPhase`) | `status` (existing) | the panel gives way to the sign-in card while a flow runs |
| `panePhase` | pane model | suppress the panel while `Disconnected` |
| `dismissed` (`{kind, at}`) | `agent:unavailable_dismissed` block meta (new key, written by the pane) | a dismissal holds in every window |
| `now` | a 60 s tick + a timer at `resetsAtMs` | "in 24 min", healing at the reset |

### 4.3 States and precedence

The union of `kind` (the exact words in §6):

```
none | stopped | cant_start | no_account | sign_in_expired | signed_out |
route_credits | route_refused | out_of_quota | spend_cap | api_offline |
account_removed | moved
```

The first ten are **blocking** (the agent cannot take a turn now). The last two are **informational** (it can).

One state wins, in this order:

1. `cant_start` — srv says a start would be refused now (`AgentRuntime.blocked`) and a message waits.
2. `stopped` — the person stopped it (`agent:desired === "stopped"`).
3. `no_account` — no account linked for the provider.
4. `sign_in_expired` — the linked account is `needs_reauth` or `invalid`, or `expired` with an `auth` failure beside it.
5. `signed_out` — the provider refused the sign-in (`auth`, or srv `signed_out`).
6. `route_credits` — `usage_limit` with the route-credits title.
7. `route_refused` — `route_refused`.
8. `out_of_quota` — `usage_limit` (any window, known or unknown reset), while the reset, if any, is ahead.
9. `spend_cap` — `agent:spend_stopped` for this UTC day.
10. `api_offline` — the model API is `offline`, `degraded` past the existing quiet period, or the CLI is retrying.
11. `account_removed` — the credentials-revoked event, no blocker above.
12. `moved` — `agent:account_move` newer than the pane's last completed turn, no blocker above.

A blocking state that the live facts no longer support is **healed**, and the panel goes without a click (the existing verdict rule). A `stopped` agent is never "healed" by a completed turn (it has none); it clears when it starts.

### 4.4 Visibility: never two

At most one of these renders in the pane's bottom stack: **the panel**, the **failure row**, and the surfaces the panel absorbs (stopped banner, spend card, API retry row, credentials chip, held-input zone).

- A blocking state → the panel, and the failure row is not rendered (even when the failure record is the source: the panel *is* that row now).
- No blocking state, and the failure row's verdict is active (a non-account cause) → the row, and no panel.
- No blocking state and no row, and an informational state → the panel, info tone.
- The pane is `Disconnected` → neither; the disconnect banner explains why nothing is current; the panel returns when the stream does.
- The sign-in flow is running (`authUrl` set) → the flow card, and the panel is not rendered; when the flow ends, the panel returns if its state still holds.
- The `PendingMessagesPanel` (messages queued behind a busy turn) is not an "unavailable" surface and may sit above the panel; a busy turn and a blocking state do not coexist in practice, and if they do, the panel is the one that says why the turn cannot continue.
- The container-preparing row and the model-undone card are progress and undo surfaces, not availability; they may sit beside the panel, and the panel is never shown for a container that is merely starting.

The account picker and the "More" menu are transient context menus (`ContextMenuModel`), not panels.

### 4.5 Live, debounced, and never stale

- **Derived, not copied.** Every input is an existing reactive atom or feed (`agentruntime` feed, block meta atoms, account cache, connectivity, the spend meta). A switch in Connectors, a reset passing, a new account, or a clean turn flips the derived kind in **every** window; nothing is local-only.
- **Entry debounce: 1500 ms.** A blocking state must hold for `PANEL_DEBOUNCE_MS` before the panel appears, so a one-second blip (a 429 that clears, a send that briefly reads limited) never flashes. A state that heals inside the window never shows.
- **Exit is immediate.** A healed or cleared state removes the panel on the same read; no "recovered" note first.
- **Mount.** A persisted failure is judged before it is shown, exactly as the failure row does today (`failureVerdict` and `SEED_WAIT_MS`): a pane opened after the cause ended shows nothing; one opened while it holds shows the panel after the live facts settle.
- **Dismissal.** Dismiss writes `agent:unavailable_dismissed = {kind, at}` on the block (one `SetMetaCommand`), so it holds in every window. It is cleared when the kind changes (a new failure, a new reset, a new move) or on the next completed turn. A dismissal never removes the composer chip's affordance; the chip is the standing way back in.
- **Not dismissible:** `cant_start` (it is the answer to the waiting message) and `stopped` (it has its own Start); everything else has a ✕.

### 4.6 Accounts: none, one, several

`useAccountBinding` (already the pane's account source) is extended to expose:

- `currentAccount` — the linked account for the provider, with `label`, `sign_in`, `quota`;
- `switchCandidates` — accounts of the same canonical provider, `sign_in` `valid`/`ok`, `quota.state === "ok"`, not the current one, not in an open account episode;
- `signedOut` — the existing flag.

Then the primary action is:

| Candidates | Primary |
|---|---|
| 0, and the provider can sign in another account (the in-app flow exists) | "Add another account…" — the panel's sentence still gives the reset, so waiting is the other choice |
| 0, and the provider cannot sign in another in-app | "Upgrade plan" (the provider's plan page, via the existing `provider-guide.ts` link; Connectors → Accounts when no link is known) |
| 0, no account at all | "Sign in" (or "Add account" when a sign-in is already known) |
| exactly 1 | "Switch to {name}" (direct `agent.account.switch`, no menu) |
| 2 or more | "Switch account…" (the composer chip's own menu, anchored at the click) |

This is the one place the old "Accounts (switch / upgrade)" wording is allowed to become several actions; it must never claim a switch when there is nothing to switch to. With no other account, the sentence states the reset (`§6`, row 8) so waiting is a real choice; there is deliberately no "Wait" button, because it would do nothing.

**Container and headless agents.** The sign-in is a browser flow (the existing `AgentAuthPanel` / provider login). For a container agent, or one whose CLI has no display, the auth states add one clause — "The sign-in opens in your browser; this agent has no display." — and the primary reads "Sign in in browser". Nothing new is transported: it starts the same flow, and the panel gives way to it (§4.4). A container agent that cannot reach the model gateway at all is a separate failure (`route_refused`/`spawn_failure`) and keeps its own surface; the panel does not invent a sign-in for it.

### 4.7 The one automatic retry

A usage limit keeps the existing behaviour of `useAgentFailure` (`RESEND_AFTER_RESET_MS` plus jitter): the failed turn's message is sent once, on its own, shortly after the reset, which is what makes the sentence "messages go out then" true. The panel does not add a second retry. A refused sign-in has no such resend — a sign-in clears it. A blocked start wakes when the message can be delivered. The panel's "Retry now" is the manual path and goes through the same recovery as today.

### 4.8 The panel's state, not the transcript's

The transcript still records what happened (the failure note, the model's own error text, a `[AgentMux]` note about a move). The panel is the live answer, not a replacement for the record; Copy details is how a person takes the record somewhere else.

## 5. The panel

Chrome, top to bottom (all optional parts collapse):

1. **Sigil** — one icon per state (suggested: key for auth, clock for quota, card for spend, plug for route, cloud-off for API, user-minus for account removed, arrow for moved, square for stopped, triangle for can't start), `aria-hidden`; the word beside it carries the meaning.
2. **Title** — one short line; the accessible name of the panel.
3. **Sentence** — one plain sentence (two at the very most), wrapping; the accessible description.
4. **Waiting chip** — "N messages waiting" when N > 0; a button that expands the held list (text preview, time, Cancel, Send now). For a worker with no pane, the same count is on its Swarm row (existing "N held").
5. **Actions** — one primary button with a text label; the secondary actions beside it on wide panes, behind a "More" menu on narrow ones; the close always last.
6. **Expanded body** (Details) — the explanation, the exact reset (full date and time zone), the raw code in small monospace (`usage_limit · seven_day`), the stderr tail when there is one (max-height, scroll, wraps), and Copy details.

**Accent:** error for signed out, route, quota; warning for expired login, spend cap, offline, account removed, can't start; informational accent for no account and moved; neutral for stopped. The accent is never the only signal: every state has a distinct word and icon.

**Copy details** produces the same report as today (`formatErrorReport`), with the state's title and sentence first and the code, reset ISO and detail after it.

## 6. Exact wording (approved 2026-12-13)

Placeholders: `{provider}` = the provider's display name ("Claude", "Codex", …); `{account}` / `{previous}` = account labels; `{window}` = "5-hour", "weekly", "monthly", or "quota" when unknown; `{time}` = the reset in the person's clock (`7 PM`, `Sun 7 PM`, `Oct 26, 7 PM`); `{in}` = "in 24 min" / "in 2 h" / "in 2 d"; `{spent}` / `{cap}` = dollars.

| # | Kind | When | Title | Sentence (one, plain) | Primary | Secondary |
|---|---|---|---|---|---|---|
| 1 | `cant_start` | A message waits and srv refuses a start | **Can't start yet** | "{blocked reason}." | **Try again** | Open My Agents, Details |
| 2 | `stopped` | The person stopped the agent | **Stopped** | "This agent is stopped. Its conversation is kept." | **Start** | Details (a start refusal only) |
| 3 | `no_account` | No account linked for the provider | **No account linked** | "This agent has no {provider} account yet, so it can't take a turn. Sign in to give it one." | **Sign in** | Use an existing account… (only when the provider has one), Open Connectors → Accounts, Dismiss |
| 4 | `sign_in_expired` | The linked account needs re-auth | **Sign-in expired** | "This agent's {provider} sign-in expired, so it can't take a turn until it is signed in again." | **Sign in again** | Use another account…, Details, Dismiss |
| 5 | `signed_out` | The provider refused the sign-in | **Signed out** | "The provider refused this agent's sign-in, so it can't take a turn until it is signed in again." | **Sign in again** | Use another account…, Sign in via terminal, Copy details, Details, Dismiss |
| 6 | `route_credits` | The route's key has no credits | **The model route is out of credits** | "The route this agent runs on has no credits left, so every agent on it waits until its key has some." | **Open Connectors → Accounts** | Retry now, Copy details, Details, Dismiss |
| 7 | `route_refused` | The route refused the request (no access, a missing key, a token for another route) | **The model route refused the request** | "The route refused this agent's request, so it can't take a turn on it. Check the route's access and key." | **Open Connectors → Accounts** | Retry now, Copy details, Details, Dismiss |
| 8 | `out_of_quota` | A plan window is used up, reset ahead or unknown | **Out of quota** | "The {window} limit is used up until {time} ({in}), so this agent can't take a turn. Messages sent to it are kept and go out then." / no reset: "The {window} limit is used up, so this agent can't take a turn; it can again when the limit lifts or on another account." | **Switch to {account}** / **Switch account…** / **Add another account…** / **Upgrade plan** (§4.6) | Add another account… (when the in-app flow exists), Open Connectors → Accounts, Upgrade plan, Copy details, Details, Dismiss (those that are not the primary) |
| 9 | `spend_cap` | A daily cap is reached (agent or route) | **Daily spend cap reached** / **The route's daily cap is reached** | "This agent has used {spent} of its {cap} daily cap, so its requests are refused until the cap is raised or the day ends (UTC)." / route: "Every agent on {route} waits until the route's daily cap is raised in Settings or the day ends (UTC)." | **Raise cap** / **Open Settings** | Reset today (agent only), Details, Dismiss |
| 10 | `api_offline` | The model API is down or degraded, or the CLI retries | **Can't reach {provider}** | "The {provider} API isn't answering, so this agent's messages wait. AgentMux keeps trying and sends them when it is back." / degraded: "The {provider} API is having trouble, so messages may wait. AgentMux keeps trying." | **Retry now** / **Stop retrying** (while a ladder runs) | Copy details, Details |
| 11 | `account_removed` | The identity account was deleted or unlinked under the pane | **Account removed** | "The account this agent was running on was removed. It keeps working until it restarts; sign in before then." | **Sign in** | Details, Dismiss |
| 12 | `moved` | AgentMux moved the agent to another account | **Moved to {account}** | "AgentMux moved this agent to {account} after {previous} hit its limit. Its conversation goes on here." | **Undo** | Dismiss, Details |

Notes on the wording, to approve with the table:

- **The raw code is never the title or the first line.** It appears only in the expanded body, small and monospace, with the window and the reset in ISO form (`usage_limit · seven_day · reset 2026-12-15T02:00:00Z`).
- **The reset is exact on hover.** The sentence says `{time}` and `{in}`; the time's tooltip (and the Details body) gives the full date and the time zone (`Monday, 15 December 2025 at 6:00 PM PST`), via `Intl.DateTimeFormat(..., { dateStyle: "full", timeStyle: "short", timeZoneName: "short" })`. A missing reset omits `until {time} ({in})` entirely rather than saying "soon" or guessing.
- **The window is named in plain words**: `five_hour` → "5-hour", `seven_day` → "weekly", a spend/monthly window → "monthly", anything else → "quota". Unknown is never printed as a code.
- **A long account or route name** is cut to 28 characters with an ellipsis in the sentence and the primary label, and the full label is in the button's tooltip.
- **`Undo`** is offered only while the previous account is still signed in and not itself in an open limit episode; otherwise it becomes "Switch account…".
- **A worker agent with no pane** uses the same table for its chip and line; its leader sees it in the Swarm, and the pane's version is the fuller one. The chip is `{title}`, or `Out of quota · until {time}` / `Signed out` / `Can't start` for the three common ones, so the Swarm stays one line.
- **A container or headless agent** adds "The sign-in opens in your browser; this agent has no display." to the sentences of rows 3, 4 and 5, and the primary reads "Sign in in browser" (§4.6).

## 7. Layouts and responsiveness

The panel is a direct child of `.agent-view-zoomed`, in the bottom stack above the composer (the same place as the failure row and the spend card today), after the transcript scroll region. It therefore follows the **chrome zoom** rule (`.agent-view-zoomed > .agent-document-scroll-region ~ :not(.agent-auth-panel-card, .agent-auth-notice)`) — the same as the panels it replaces. The sign-in card keeps its existing pane-zoom exemption because it stays a direct child while it is shown; the panel is not rendered then (§4.4).

Breakpoints use the existing `agent-pane` container (declared on both `.agent-view` and `.agent-view-zoomed`, so they measure the **visual** width under pane zoom) with the tiers the repo already uses (249 px) and three new ones:

| Visual pane width | Layout |
|---|---|
| **≥ 520 px — wide** | One row: sigil + text column (title, sentence up to 2 lines) + actions right-aligned in one row; close at the end. The sentence may wrap; the actions never wrap past one line (overflow goes to "More"). |
| **360–519 px — medium** | Two rows: sigil + title + close; sentence below; actions on their own row, right-aligned, primary first. Up to 3 labelled actions; the rest in "More". |
| **250–359 px — narrow** | Stacked: sigil + title + close; sentence; the primary button **full width**; a full-width "More" button for the other actions. |
| **≤ 249 px — very narrow** | Sigil + title (the sentence clamped to 3 lines, "Details" unfolds it); the primary full width; "More" holds every secondary, Details, Copy and Dismiss; the close stays a 24 px target in the title row. |

Rules that apply at every width:

- Long sentences wrap (`overflow-wrap: anywhere`); no fixed height; the sentence is never cut without a way to read it (Details).
- Long account names and button labels ellipsize (`text-overflow: ellipsis`, `min-width: 0`) with the full text in a tooltip; a button never grows past the available width.
- The held list and the Details body are bounded to 40% of the pane's height and scroll inside; they never push the composer off screen.
- The primary action is a text button at every width; it is never icon-only.
- The close is always present and always the last action; a dismissal is never the primary action.
- The panel never covers the composer and never floats over the transcript; it is in normal flow.
- Light and dark: tokens only (`--error-bg`, `--error-line`, `--error-color`, `--warning-bg`, `--warning-line`, `--warning-color`, `--accent-bg`, `--accent-line`, `--accent-color`, `--modal-bg-color`, `--main-text-color`, `--secondary-text-color`); no raw hex; the same look with `--window-opacity` lowered.
- Motion: no pulse; the time text changes without animation; `prefers-reduced-motion` changes nothing (nothing moves).
- Forced colours / high contrast: the icon is `aria-hidden`, the word is text, and the border remains visible via system colours.
- The agent pane's compact header is untouched: the panel is the body's full statement and never moves into the header, so a collapsed header cannot hide the reason.

### Screenshot matrix (the build's visual check)

| What | Cells |
|---|---|
| States | All 12 at 800 px, dark; the blocking ten also at 360 px, light and dark |
| Widths | 240, 360, 520, 800, 1200 px, 100%, dark, with `out_of_quota` (long account name + long detail) and `api_offline` (longest sentence) |
| Zoom | 100%, 150%, 200% at 360 and 800 px, light and dark, `out_of_quota` |
| Placement | Docked, floating, maximized at 800 px; a two-pane split at 320 px |
| Expansion | Held list open (3 messages); Details open with a long stderr tail; "More" menu open |
| Platforms | Windows (author); macOS look check (Clare/Masty); Linux look check (Maricon/Opaz) — the visual-change rule |

## 8. Robustness checklist

1. **No clipping or overflow** at any width, zoom, theme, or with 400-character detail text; the panel's height is bounded and its scrollers are internal.
2. **No stale state**: the state is derived from live atoms, so the panel goes when the account, reset, spend, API or move fixes itself, in every window, without a click.
3. **No flash**: 1500 ms entry debounce; a validated seed at mount; no "recovered" note.
4. **Never two**: the precedence and visibility rules of §4.4 hold in every combination (a table test).
5. **Missing reset**: no `until` clause, no guess; the panel still says out of quota and the action is still offered.
6. **Long account names**: ellipsis + tooltip in the sentence, the primary label and the Swarm chip.
7. **Long error text**: wraps in the panel; the stderr tail scrolls with a max height; the panel never grows past its cap.
8. **No account at all vs. one vs. several**: the primary changes as §4.6; the panel never offers a switch to nothing.
9. **Accessible**: `role="status"` + `aria-live="polite"` on the text region, `aria-labelledby` the title, `aria-describedby` the sentence, real buttons with visible labels, no auto-focus, no focus trap, Escape not hijacked, the held count a button with `aria-expanded`, the relative time `aria-live="off"` so it does not re-announce every minute, colour never the only signal.
10. **Cross-window**: dismissing in one window dismisses in all (block meta); a switch in Connectors clears the panel in every pane of that agent.
11. **Disconnected / sign-in flow**: the panel yields to those surfaces and returns afterwards.
12. **No new modal**: the panel is in the pane; the picker and "More" are anchored context menus; the sign-in flow is the existing card.

## 9. What happens to the surfaces in §2

| # | Surface | Fate |
|---|---|---|
| 1 | Failure row, `auth` + `usage_limit` + `route_refused` | **Absorbed.** `failure-accessory.ts` no longer builds rows for these classes (their tests move to the state model), and `failureToRow` is called only for the other classes. |
| 2 | Synthetic "Not signed in" row | **Absorbed** as `no_account`. `decideSyntheticRow`'s dismissal logic survives as the state's dismissal; `useAuthHealth`'s recheck and `declareAuthHealthy` stay the health proof. |
| 3 | Failure row, other classes | **Kept** (the row, with its ladder and verdict). |
| 4 | In-app sign-in card | **Kept** as the flow the panel's primary starts; the panel is not rendered while it runs. |
| 5 | Stopped banner | **Absorbed** as `stopped`; `AgentStoppedBanner.tsx` and its styles are removed, and its Start command moves to the panel action. |
| 6 | Spend card + warning | **Absorbed** at the cap as `spend_cap`; the 80% warning stays as a quiet one-line note above the composer (it is not a "cannot run" state), and `AgentSpendCard.tsx` is removed. `spend-stopped.ts` stays the source. |
| 7 | API retry row | **Absorbed** as `api_offline`; `ApiRetryRow.tsx` is removed, `useApiRetryState` stays the source. |
| 8 | Held input zone | **Absorbed**: the count chip and the expanded list are in the panel; `offline-input.ts` stays the source and `HeldInputPanel.tsx` is removed. The send/retry/cancel notices become the panel's one-line note (same wording). |
| 9 | Credentials-revoked chip | **Absorbed** as `account_removed`; `AgentCredentialsRevokedChip.tsx` is removed, the event subscription moves into `useAgentUnavailable`. |
| 10 | Composer account chip | **Kept** as the standing selector; the panel's switch action opens its menu. |
| 11 | Account availability strip | **Kept** (account level, outside the pane), reading `unavailable-projection.ts` for its words. |
| 12 | Swarm chip / line / runtime chip / no-pane rows | **Kept**, reading the same projection; the no-pane worker's `held_for_you` count is the panel's count. |
| 13–16 | Disconnect banner, session notices, model choice, route chooser | **Unchanged**, and never stacked with the panel per §4.4. |

## 10. One small backend addition

Everything else already exists. Two facts are missing and are needed for the wording above:

1. **`AgentRuntime.held_for_you: u32`** — messages AgentMux holds for the agent (jekt held). Today only `jiekt_held_targets()` is read per runtime refresh (`crates/srv/src/server/agent_runtime.rs:208`); add a single count query beside it (`jiekt_held_for_target(uid, …).len()` per agent, or one grouped `jiekt_held_counts()` in `crates/srv-core/src/backend/storage/jekt_held.rs`), exposed on the row and in the `agentruntime:changed` event. The pane adds its own `agent:held_input` count. The count is not sensitive; no account id is added to any cross-machine answer.
2. **`agent:account_move` block meta** — written by `crates/srv/src/server/account_episodes/switch.rs` on every switch (it already has `from` via `RUN_ACCOUNT_META_KEY` / the identity link, and `to` with its label): `{from, from_label, to, to_label, at, by}` where `by` is `failover`, `failover:expired`, or the actor. The pane shows it as `moved` only for the two failover actors: an operator switch is the person's own action and the composer chip already shows the account. It is overwritten by the next move and is not read for a move older than the pane's last completed turn. No new RPC.

The dismissal key (`agent:unavailable_dismissed`) is written by the pane with the existing `SetMetaCommand`; no srv change.

## 11. Tests

**`agent-unavailable.test.ts` (pure table):**

- every input combination in §4.3 gives the expected `kind`, title id, sentence id, primary and secondaries;
- precedence: `stopped` beats quota; `no_account` beats quota; route credits beats plan quota; a healed verdict gives `none`;
- 0 / 1 / N candidates give the expected primary labels and never a switch with none;
- reset words: today / weekday / date, `in` rounding, no reset, a past reset (healed);
- window words: `five_hour`, `seven_day`, spend/monthly, unknown;
- long labels cut at 28; the full label kept for the tooltip;
- held count: 0 hides, N sums pane and srv;
- dismissal key shape and the "cleared when the kind changes" rule.

**`useAgentUnavailable.test.ts`:**

- entry debounce with fake timers (a 1 s blip never shows; a 1.5 s state shows once);
- heal clears on the next read, no note;
- a persisted failure at mount is judged before it shows (`SEED_WAIT_MS`), healed shows nothing;
- the sign-in flow hides the panel and returns it after;
- `Disconnected` hides it;
- the dismissal writes once and clears on a new kind.

**`AgentUnavailablePanel.test.tsx`:**

- each of the 12 states renders its exact words and one primary;
- only one panel renders when every source is present (never two);
- the failure row is absent for `auth`/`usage_limit`/`route_refused` and present for `context_exceeded` with no panel;
- a11y: roles, labels, button names, the held button's `aria-expanded`, the time's `aria-live="off"`;
- narrow: the "More" menu contains the secondaries; the primary is full width;
- Details opens and scrolls; Copy produces the report.

**`unavailable-projection.test.ts`:** the Swarm chip, row line and tooltip for the common states; the no-pane worker's count.

**srv (`agent_runtime` tests):** `held_for_you` counts held rows, drops to 0 on replay; `agent:account_move` is written on a failover and on an operator switch, with both labels and the actor, and overwritten by the next move.

**Repository gates:** `npx tsc --noEmit -p tsconfig.citypecheck.json`, the vitest files above, the i18n dictionary tests (`en.json` keys exist; no literals where keys are required), `cargo check --tests -p agentmux-srv-core` and the touched srv test.

## 12. Non-goals

- No account, billing, quota or failover policy change; the panel only reports and offers the actions that exist.
- No container/headless sign-in transport change: the panel names where the sign-in opens, and reuses the same flow.
- No change to the composer chip's role, the account picker, or the account strip.
- No new store, no mirrored state, no polling loop (only the existing 60 s tick and a timer at the reset).
- No modal; no change to the kept OAuth pane modal or the sign-in card.
- No new operator-only gate; the actions are the person's, as today.
- Not folding the non-account failure classes or the transient retry ladder into the panel (they keep their row).

## 13. Decisions (answered 2026-12-13)

The operator approved the spec with "green light agent cant run"; the six decisions are answered as this spec recommends, so the build follows the recommended column below.

1. **The wording table in §6 is approved as written** — it is the build's wording.
2. **`stopped` is in this panel** — yes. It is the same question ("can it take a turn?") and it must not stack with the quota panel. The stopped banner is removed.
3. **`out_of_quota` is dismissible** — yes. The reset stays in the Swarm chip and the composer account chip stays as the way back in.
4. **When there is nothing to switch to** (§4.6): "Add another account…" as the primary where the in-app sign-in exists, else "Upgrade plan"; never a generic "Open Connectors → Accounts" as the primary.
5. **`moved` auto-clears after the next completed turn** — not on a timer.
6. **`api_offline` while a ladder runs**: "Stop retrying" is the primary (what the retry row offers today); after the ladder, "Retry now".

## 14. Proof

- A task dev build from this branch/`origin/main`, with the scripted fake CLI (`scripts/ui-screenshots/fake-claude/cli.mjs`) so no account, quota or network is spent, scripted to produce: a usage limit with each window and with no reset; a route-credits 402; a route refusal; an expired login; a signed-out spawn gate; a spend stop; an API outage; a failover move.
- Screenshots per §7's matrix, taken for the build's PR (the UI-change task needs media).
- A two-window check: dismiss in one, see it go in the other; switch the account in Connectors, see the panel clear in both.
- The macOS and Linux look checks, reported pass/fail per item; the PR body names the platforms and the commit checked.
