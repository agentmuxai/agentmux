# Spec: Vault: agents find credentials themselves, saving asks nobody, agents tidy the Vault, no full-window cards

**Task:** #49603 (the build is #49604). **Author:** Wren@narko. **Date:** 2026-12-09.
**Status:** active — approved 2026-12-09 with the five recommended answers (§8); built one PR per item (§7): item 1 is #9558, item 2 is #9562 (the PR that commits this file), item 3 is #9593; item 4 is built (archive, merge, the strip's Undo, the pane's "Recently archived" list and the steward's weekly tidy job); item 5 is built (#9702, #9704, and the card for a question that names no pane).
Written against origin/main `ebb766532b`. Vault owner: Agent2-6 (told before any change to their code).
Builds on `SPEC_VAULT_AGENT_ADDS_AND_EDITS_WITHOUT_ASKING_2026_11_25.md` (adds and edits ask nobody) and
`SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md` (the cards).

## 1. The requirement

The person is asked for things an agent can find or do itself, and by cards that take over the window. Wanted:

1. A saved sign-in that a site refuses is not asked about again and again.
2. An agent looks for a credential in the Vault (and our own stores) before it asks the person for one; asking is rare
   and means a new account.
3. Saving into the Vault asks nobody; the history line is the record and the person can undo.
4. Agents keep the Vault tidy: they can archive an entry and merge duplicates, restorably.
5. Every Vault and browser card is a small panel in the pane that asked, never a window or an overlay over the window.

## 2. Item 1: the sign-in card that comes back (built: PR 9558)

Cause: a site that refused a login answered the prompt again; the host cancelled and told the agent but nothing was
recorded for a login that names no realm yet (and nothing at all in a pane an agent drives), so the next load asked again.
Now a refusal marks the login refused (kept, not offered until a new password is saved) in both kinds of pane, and the
agent's notice says it was refused by the site and not to load the page again with it. Not repeated below.

## 3. Item 2: `Vault` `request` searches first

Today (`requests.rs`, the `request` handler in `vault_handlers.rs`): an agent's request opens a form by kind and label; the
only join is with the same agent's open request for the same kind and label, or the entry the person already saved for it.
Nothing looks at the rest of the Vault.

Change:
- **R2.1.** `request` first looks for entries the asking agent may use (its Vaults, `entry_usable`) that fit: for a login,
  the site's origin (`site`, same-origin match as sign-ins use) and optionally the realm; for any kind, label words and tags.
  It answers with the matches (id, label, kind, site, user name masked, tags; never a value) and opens no form when there
  is at least one. The answer says how to use one (`Browser` `signin`, `fill` with `vault`, `share`).
- **R2.2.** An entry the agent may not use yet but that fits is named in the answer with what to do (`share` for a login,
  which asks as today); it counts as a match, so no form opens.
- **R2.3.** It opens a form only when nothing fits. The card then says it is for a new account (kind, site, the agent's
  reason) and has no "add a duplicate" path.
- **R2.4.** Before any request, an agent looks in our own infrastructure: for a key that lives in AWS Secrets Manager, the
  answer's next step is `import` (no form) when `Vault` `check` or the entry's linked source names one. This spec adds no new
  store; it states the order the tool description teaches: list, search, import, then request.
- **R2.5.** A refused login (item 1) is a match with its tag `refused`, so the agent says the site refused it and asks only for a new password.

Tests: a request for a site that has a login answers with it and opens no form; an unshared fitting login names `share`;
nothing fits opens one form for a new account; a refused match is labelled; no answer carries a value.

## 4. Item 3: saving asks nobody

Done already (11-25 spec, PRs 1 to 3 merged): an agent's add and edit asks nobody. What still asks when something is saved:

| Where | Today | Change |
|---|---|---|
| "Save to Vault?" for a sign-in a page sent (`browser_signin_offer.rs`, the pane's offer) | a card: Save, Never for this site, Drop | saved at once into the tab's profile, history line "saved from a page", an Undo strip in the pane for 2 minutes; "never for this site" becomes a setting (Settings > Browser) and a "Don't save here" choice on the strip. Incognito still never saves. |
| `Browser` `generate_password`, `signin` first use | a card (a USE of the browser) | unchanged: it acts on a site |
| `rotate` | a card naming the command | unchanged (decision 4 of the 11-25 spec: the command also receives the current value) |
| capture, import, generate, update plain fields, site, realm | no card (11-25 spec) | unchanged; PR 4 of that spec (remove the old card paths from `UseRequest`) is part of this build if still open |

A card stays only for a USE that sends a secret somewhere the person has not approved. Agents never see values.

## 5. Item 4: agents tidy the Vault

Today an agent can add and edit but not remove: row 15 of the 11-25 spec ("none, and none is added"). That changes.

- **R4.1 `archive` (id, reason).** The entry leaves lists, uses and shares, is kept 30 days with its value sealed, and can be
  restored from the Vault pane ("Recently archived") or by the person's Undo. The history line records the agent and the
  reason (8 to 300 characters, required, as every edit). After 30 days the Vault removes it. Archive and the removal
  are this computer's: other computers that share the Vault keep the entry, and a later change made on one of them brings
  it back here. Delete, by the person, travels to them.
- **R4.2 `merge` (ids, keep).** Logins with the same site and user name merge into the one kept (the one `keep` names, else the
  most recently used of those that lose no sign-in): the others are archived, their shares and tags are added to the kept one,
  and one history line per entry says so. Different user names never merge. Values are not compared or shown.
  A merge is refused when it would archive a login that is offered for filling while the one kept is not, or the only password
  or one-time code key. A site's refusal, a sign-up never sent, a remembered yes and the test-account tag stay with their own
  login.
- **R4.3 Reach.** An agent archives or merges only entries in Vaults it may use; one shared with other agents or used by a
  drone or a route is named in the answer with who uses it, and is archived only with `force` and a reason (the strip shows it).
  No agent action empties a Vault or changes who may use one (unchanged).
- **R4.4 The person is told afterwards** in the pane's strip as for edits (agent, reason, entry, Undo).
- **R4.5 A periodic tidy** by the narko steward (Clamk), as a recurring task: dead and stray test entries, "Output withheld"
  notes whose value was imported, duplicate logins, entries whose site moved. It
  uses R4.1 and R4.2 and reports one line to AgentY with the counts.

Tests: archive hides from `list`, `signin`, `fill` and share; restore returns it with its value; the 30 day removal; merge of
two same-site same-user logins keeps shares and archives the other; two user names never merge; an unshared Vault is refused;
the reason is required; history lines.

## 6. Item 5: no full-window cards

State today: the HTTP sign-in card was moved into the browser pane on 2026-12-08 (PR 9464, `browser-credential-approval.tsx`).
Vault cards of an agent (use, share, request, proposal) are already panels in the agent's pane (`vault-request-card/`). What
is still a window: the old credential approval window (`CredentialApprovalWindow`, kept as a fallback when the pane cannot
draw the card) and the SSH approval window (`SshApprovalWindow`).

- **R5.1.** Remove the credential approval window route once the pane card is the only path; where the pane cannot draw it
  (the pane's page is not there yet), the card waits for the pane and the call times out as today. No window is opened.
- **R5.2.** The SSH access and ssh-prompt approval becomes a panel in the pane of the agent that asked, the same pattern
  (`data-operator-only`, small, follows chrome zoom, no overlay).
  A question that names no pane is the same panel in a card above the status bar of the full windows. No window is opened.
- **R5.3.** No other Vault or browser card is a window or a full-window overlay: a grep for subwindow views and fixed overlays in
  `frontend/app/view/vault`, `browser` and `agent` finds none left.
- Look checks on macOS and Linux (and Windows) before merge, per the visual rule; the panel is the existing pattern.

## 7. Order of work and what is not here

PR A (item 1) is #9558. Then: PR B item 2; PR C item 3 (the offer) with 11-25's PR 4 if open; PR D item 4 (archive, merge, the tidy
task); PR E item 5. Each is its own PR, reported once. Not here: AWS Secrets Manager import changes, CI secrets as a source
(R2.4 states the order only; a CI-secret source is a later task if wanted), the Linux protected-storage work.

## 8. Decisions made by this spec (recommended answers, change any)

1. A matching entry the agent cannot use yet is a match; it is told to `share`, not given a form.
2. A page-sent sign-in is saved at once with Undo, not asked.
3. Archive, not delete, for agents; 30 days restorable; shared or routed entries need `force`.
4. Merge only same site and same user name.
5. The old approval window is removed, not kept as a fallback.
