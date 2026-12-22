# Spec: prompt cards coloured by type, so what the person must do is clear at a glance

**Status:** active — approved; PR 1 of 3 is #10194 (Kanban #50268). Requirements only; no code. Owner: AgentX. Task: Kanban #50267 (build #50268 starts after approval). Not a new feature: polish of existing cards, allowed under the beta freeze. Inventory read from current main (`a3db17a5e7`).

## 1. Problem and goal

AgentMux raises about thirty kinds of card and prompt to the person (inventory, section 3). They look alike: the same panel, the same Allow/Deny pair, and one accent for many meanings. Two things go wrong:

1. **A card that asks the person to DO something looks like one that asks them to ALLOW something.** A "your turn" hand-off (type a password, solve a captcha, then press Done) shares its look with approvals. Observed in use: hand-off cards were answered Done within one to six seconds with nothing done, most likely because they read as one more approval.
2. **Colour carries no meaning.** The same fluorescent "attention" tone marks a hand-off, a take-control request, a page dialog and a widget approval; red marks both "run this terminal line" and "turn on auto-approve"; a refusal looks like a notice.

**Goal.** Every card shows, in one glance and before reading: *what class of thing is this* (blocked, confirm, allow, your turn, question, notice) and *what the person is expected to do* (act, decide, or just know). One colour, one icon and one short label per class, from tokens the theme already has, readable in light and dark and by colour-blind people.

**Non-goals.** No change to what any card asks, its buttons' wording, its approval logic, or which ones are modals (window modals stay the deliberate exception; panels stay panels). No new theme tokens. No animation beyond what cards have.

## 2. The classes (the proposal)

Six classes. Colour reinforces; the **icon and the label carry the meaning** (a card is never colour-only).

| Class | Label | Colour (existing tokens) | Icon | Means | Buttons it may have |
|---|---|---|---|---|---|
| **Blocked** | "Blocked" | Amber: `--warning-*` (`am-warn`) | triangle with exclamation | Something cannot go on until the person acts, or the app or an agent was refused. Waiting on you. | Fix/Open (the step that unblocks), Dismiss |
| **Confirm** | "Confirm" | Red: `--error-*` (`am-error`) | shield with exclamation | An act that cannot be undone, leaves the machine, acts as the person, or widens a power: delete, send, run a terminal line, desktop control, upgrade, turn on auto-approve, change sign-in methods. | Confirm (red), Cancel (default focus) |
| **Allow** | "Allow?" | Blue: `--accent-*` | open lock | A routine, reversible permission: use a saved sign-in, take control of a pane, go to another site, a camera or upload. | Allow, Deny, Always where it exists |
| **Your turn** | "Your turn" | Magenta: `--attention-*`, **used for nothing else** | hand | The person must do something in the page or app that an agent cannot (type a password or code, a captcha, a payment, a hand-off). | one **Done** (gated, section 4), Cancel |
| **Question** | "Question" | Neutral: panel colours | question mark in a circle | An agent asks which option, or for input; no permission involved. | the options, Other |
| **Notice** | "Notice" | Green: `--success-*` (`am-ok`) | check or info circle | It happened, or you should know; nothing to do. Clears by itself (12 s as today; a refused credential stays). | Dismiss, a link |

Rules:
- **Magenta means "do something"** and is removed from the cards that use it today for other things (take control, page dialog, widget approve become Allow or Confirm). A person learns one rule: a magenta card is waiting for their hands, not their permission.
- **Red is rare.** Routine approvals are blue, so red keeps its force. A card is red only when the action is destructive, outward or widens a power (the test is in section 5).
- **Goes ahead unless you stop** (agent-start countdown, upgrade countdown): the card takes the class of the action about to happen (blue for starting an agent, red for an upgrade) and keeps its countdown bar; the bar is the marker for "this proceeds by itself".
- **Mixed cases.** A refusal that offers a fix is Blocked (not Notice). A destructive confirm the person started themselves (delete this) is Confirm, not Blocked. If two classes fit, the more demanding wins: Your turn, then Confirm, Blocked, Allow, Question, Notice.

**Accessibility.** The class label text and icon sit on every card, so meaning does not depend on hue (amber/green/red are separated by icon and label as well). Each colour pair (bar, icon, label on the panel background) meets WCAG AA contrast in both light and dark themes; the build checks this for every theme and lists any failing pair. A fixed left bar (4 px) and a tinted header carry the colour; the card body stays the neutral panel colour so long text stays readable. A card never uses colour alone to separate Confirm from Cancel: Confirm names its action ("Delete 3 files"), not "OK".

## 3. Inventory and class of each card (from current main)

| Card (file) | Class |
|---|---|
| Browser hand-off, kind `handoff` (`view/browser/attention-kinds.ts`) | Your turn |
| Browser take control, kind `take` | Allow |
| Navigation off allowed sites, kind `navigation` | Allow |
| Browser notice (frame off list, copy failed), kind `notice` | Notice; "blocked navigation" and "upload chooser needs you" are Blocked |
| Browser powers grant (terminal, uploads, Enter-Space, auto-approve), kind `bypass` | Confirm |
| Run a terminal line from a page, kind `line` | Confirm |
| Page dialog (alert, confirm, leave), kind `dialog` | Allow (Leave/Stay) |
| Saved sign-in use (`browser-credential-approval.tsx`) | Allow |
| Sign-in offer, save or undo (`browser-signin-offer.tsx`) | Allow |
| HTTP Basic/Digest sign-in (`BrowserAuthModal.tsx`) | Your turn (the person types the credential); stays a pane modal |
| Vault use of a secret (`vault-request-cards.tsx`, `VaultUseCard`) | Allow |
| Vault request for a new entry (`VaultRequestCard`) | Your turn (the person fills a form) |
| Vault proposal (`vault-proposal-cards.tsx`) | Allow |
| Agent start with countdown (`agent-notice-card.tsx`) | Allow, with countdown bar |
| Agent notice line (refused credential, memory limit) | Blocked |
| Shutdown confirm (`shut-down-agent.ts`) | Confirm |
| App upgrade request (`upgrade-requests.tsx`) | Confirm, with countdown bar; stays a window modal |
| Desktop control request (`desktop-request-card.tsx`) | Confirm |
| Widget install (`widget-install-card.tsx`) | Confirm (key changed) or Allow |
| Folder overlap, pin and service asks | Allow; Confirm for a pin or service key change |
| Jekt needs you (`JektNeedsYouCard.tsx`) | Confirm (sensitive, escalated) |
| SSH approval (`ssh-approvals.tsx`) | Allow; "secret" prompt is Your turn |
| Agent question (`AgentQuestionPanel.tsx`) | Question |
| Harness tool approval (`AgentDecisionPanel.tsx`) | Allow; Confirm when high risk |
| Destructive or outward confirm (`ConfirmPanel` with `destructive`; pane close, memory confirms) | Confirm |
| Window confirm (`confirm-modal.tsx`) | Confirm (window modal stays) |
| User input with countdown (`userinputmodal.tsx`) | Your turn; window modal stays |
| Pane camera or microphone permission | Allow |
| Chat toast, status notices (`Notice.tsx`) | Notice |

Not covered by the inventory (the builder finishes it): the committing-click approval path in the browser host, toast tone types, and any harness-specific card.

## 4. The hand-off card and its Done

The hand-off is the card that caused this spec, so it gets more than a colour:

- **The first line says what to do**, in the card's own words ("Type your password in the page, then press Done"), under the label "Your turn" and the hand icon. No Allow/Deny pair: a single Done and a Cancel.
- **Done is gated by evidence that something happened.** While nothing observable has changed since the card appeared (URL, page title, or a field of the page changed from empty to filled; the host knows this for its own pane), pressing Done opens an inline panel in the card: "Nothing in the page has changed yet. Did you finish?" with "Yes, I finished" and "Not yet". It is never a modal and never silently refuses (a hand-off can finish with no visible change). A Done after a real change goes straight through.
- **The answer records how it was given** (changed or not, seconds since the card appeared), so the agent and the log can tell a real hand-off from a reflex click; the agent is told "pressed Done after N s; page unchanged" and can ask again.
- A hand-off outlives a casual glance: it stays in the pane until answered or cancelled, and a second one for the same step replaces the first instead of stacking.

## 5. How a card gets its class

One table, not per-card choices. A card declares a `PromptClass` (`blocked | confirm | allow | your-turn | question | notice`); the class decides colour, icon and label. The test for Confirm vs Allow, written once and applied by the card's author:

- Confirm if **any** is true: it cannot be undone; it sends something out of the machine or acts as the person; it changes a sign-in method, a key, billing or a security setting; it widens what an agent may do without asking (a power, auto-approve, desktop control); it runs a command.
- Otherwise Allow.

A card that sets no class falls back to Notice and logs a warning in development, so a new card cannot ship unclassed.

## 6. Where it applies

A shared frame (left bar, tinted header with icon and label, neutral body) used by:

1. The browser attention banners (`attention-kinds.ts` becomes the class table for browser kinds: the `tone` becomes a `class`).
2. The pane request cards (`paneRequests` consumers: Vault, agent notice, desktop, widget, pins, folder overlap, services).
3. `ConfirmPanel` (adds the class and icon; `destructive` maps to Confirm).
4. `Notice.tsx` (its tones map to Blocked, Notice and Allow).
5. The agent question and decision panels (Question; Allow or Confirm).

Window modals keep their frame and get the label, icon and colour of their class in the header only. Wording of every button stays; only the header and bar are new.

## 7. Tests and the look check

- Unit: the class table covers every card id in the inventory (a test fails on an unclassed one); the Confirm test cases (a delete is Confirm, a saved-sign-in use is Allow); the hand-off's Done opens the "did you finish?" panel when nothing changed and passes through when something did; one hand-off per step.
- A contrast test that computes the AA ratio for each class colour pair against the panel background in every shipped theme.
- **Screenshot matrix (macOS and Linux look checks before merge; wide and narrow; light and dark; one colour-blind simulation):** one card of each class, the hand-off with the "did you finish?" panel open, a countdown card, a stack of three different cards, a long-text card.
- The builder takes the screenshots from a testbed host build.

## 8. Decisions for the person

1. **The six classes and their colours** as in section 2 (amber blocked, red confirm, blue allow, magenta your turn, neutral question, green notice), or other colours. In particular: **a separate blue "Allow" for routine permissions** (recommended, so red stays rare), or fold Allow into Confirm (red for every approval).
2. **Magenta reserved for "Your turn"**, taken away from take-control, dialogs and widget approvals (recommended).
3. **The hand-off Done check** (section 4): the "did you finish?" panel when the page has not changed (recommended), or a Done that stays disabled until it changes.
4. **Scope of the first build:** browser banners and pane cards first, then ConfirmPanel, Notice and the question and decision panels (recommended), or everything in one PR.

## 9. Smallest first slice and size

PR 1: the class table, the shared frame, the contrast test, and the browser attention banners including the hand-off card and its Done check (the case that motivated this). PR 2: the pane request cards. PR 3: `ConfirmPanel`, `Notice`, question and decision panels and the window-modal headers. Each is a visual change with the macOS and Linux look checks. No data, API or setting changes.
