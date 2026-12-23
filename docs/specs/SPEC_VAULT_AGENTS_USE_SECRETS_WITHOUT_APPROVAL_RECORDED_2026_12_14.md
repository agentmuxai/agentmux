# Spec: agents use a Vault secret without a person's approval; every use is recorded with its reason

**Status:** active — the design is approved; slices 1 and 2 (PRs #10077 and #10087), 3a (no new lease, #10097) and 3b-i (the lease code deleted) are merged. Slice 3c, in the PR that follows, takes the last cards off taking and entering a password: a share of a login with the agent's own profile (an HTTP-prompt share included), a use of a value or a place an agent set, a field in a site's frame and an Incognito sign-in all go ahead on the agent's reason and are recorded; an agent sets a login's realm and proxy, and a site or extra origin of the same registrable domain as one the login has, at once on any login it may use (the old details kept 7 days, the change shown to the person), while a site of another registrable domain (or a first site on a login whose value the agent did not generate) is filed as the sensitive operation `vault_place_add`, which the super agent reviews and the person can veto, and is made when its countdown ends (an api-key's service changed to another domain, or removed, waits the same way, and no agent sets the mark that says the person approved a sign-in box); a login used at a site it is not saved for, or in a frame of another registrable domain than its page, is refused with the way to record the site, not asked. What still asks: a `person-only` or `master` entry, an ID, card or bank account, a new account or a password change, a copy from another service, a one-time code, a drone. The switch that turns an agent off, for every entry or for one, is made (a use by an agent that is off is refused, not asked, and each change of the switch is a line of the record); the window's strip of agents that used the Vault, with Turn off and Turn back on for each, is made too; a login an import makes takes no site on the agent's word (the site is filed as `vault_place_add` and the share waits for it); the notices on unusual use (an agent's first use of an entry, a burst of uses, a use from another host; each with This is fine and Turn off for this agent) are made, read from the record; remaining: the notice for an entry the person has never opened and the switch for one entry from the entry's own history. Verified 2026-12-16.
**Area:** Vault

## 1. Goal and non-goals

**Goal.** An agent uses a secret the Vault holds the way it uses one through the secrets command line: it asks for it, says what it is for, and it goes ahead. Nobody is interrupted. The person finds every use afterwards, in the entry's History and in the Vault's activity view, with who, when, which entry, what for, from which host and under which task. This ends the cards, countdowns and "Always" questions that today stand between an agent and a secret it was already meant to have.

**The one thing that does not change: the value never enters an agent's context.** The host types it, srv puts it into one process or one outgoing request, and the answer to the agent says only what was done. An agent cannot reveal, copy or print a value, and output that holds a value is scrubbed before it is published.

**Non-goals.**
- No change to who may sign in as whom: an agent still acts as itself, proven by its identity token, and a container agent is brokered per use with nothing written into its container.
- No new way for an agent to read a value. A secret is still never given to an agent.
- This does not touch what the person alone does: giving the Vault a credential that exists nowhere yet, second-factor codes, passkeys, captchas, payments, deleting secrets (section 4).

## 2. What exists today: every point where a person approves before an agent uses a secret

Read from current main. One shared mechanism sits under most of them: `vault_ask` shows a card with the entry, the agent and what it will do, and waits. The person answers *Allow once*, *Always* (a grant for one agent and one entry, kept in the grants table and ended when the value changes) or *Deny*. Silence is decided at 30 seconds: an api-key, login or note goes ahead, anything else is denied.

| # | Approval point | Where | What it guards | Silence |
|---|---|---|---|---|
| A1 | **Fill a field** (`Browser` `fill` with `vault`) | `browser_vault_fill.rs`, `uses.rs` | A value typed into a page's field; the card names the site and field. `Always` is per agent, entry and site | goes ahead (api-key, login, note) |
| A2 | **Sign in** (`Browser` `signin`) | `browser_signin.rs`, `shares.rs` | A saved login typed into the exact site it was saved for. `Always for <agent> on <site>` | goes ahead |
| A3 | **Sign in with a lease** | `leases.rs`, `lease_asks.rs`, `lease_card.rs` | The newer form of A2: a test-account tag gives a lease at once; any other login needs the person's card (hours and a daily cap); the `master` tag is never leased | the request lapses |
| A4 | **One-time code** (the authenticator step of a sign-in) | `browser_signin_code.rs`, `totp.rs` | A code computed from a stored seed and typed into the page | **silence is a no** (set explicitly) |
| A5 | **HTTP and proxy prompts** | `shares.rs`, `prompt_match.rs` | A login answering a site's or proxy's own prompt; its own "Always" key | goes ahead |
| A6 | **Share a login with an agent's browser profile** (`shared`, `Vault` `share`) | `shares.rs`, `inspect.rs` (`person_only`) | Which agents may even ask for a login. Only the person writes the field; an agent's request is a card | never goes ahead |
| A7 | **Run a command with secrets** (`Terminal` `run` with `secrets`, `stdin_secret`, `secret_files`) | `shell_secrets.rs`, `agent_grants.rs` | A value placed in one process's environment, stdin or a file; the card shows the command and where it runs. `Always` is per agent, entry and part | goes ahead |
| A8 | **A key in an agent's launch environment** (`NAME=vault:<id>`) | `endpoint_key.rs`, `agent_env` | The value is in the agent's own process, where the agent can read it. Allowed only for an entry in a Vault the person opened to that agent; recorded at each launch | not asked |
| A9 | **A drone's call to a site** | `drone_vault.rs` | A value in one outgoing request from a drone node; first use asks; a key saved for a site is bound to it | **silence is a no** (a drone runs unattended) |
| A10 | **Import a secret from another service** (`Vault` `import`, AWS) | `aws_import.rs`, `uses.rs` (`import`) | Copying a secret into the Vault, under a grant or profile; the card shows service, secret, target and an optional share tick | never goes ahead |
| A11 | **A value or place an agent set, not yet seen by the person** | `agent_set.rs`, `uses.rs` (`set_by`) | A later use of a value or site an agent chose; offers no `Always`; the card says who set it | never goes ahead |
| A12 | **A new account on a sign-up form** (`Browser` `generate_password`) | `browser_account.rs` | An agent creates an account with a password the Vault makes; `Always for <agent> on <site>` is a site permission | silence is a no |
| A13 | **A password change on an existing account** | `browser_change.rs` | A wrong change locks the person out; asked every time, no `Always` | silence is a no |
| A14 | **Card, ID and bank-account entries** | `card_target.rs`, `card_fill.rs`, `uses.rs` | A card is typed into a form; an ID or bank account is used; never `Always` for an ID or card | never goes ahead |
| A15 | **A request for a credential that exists nowhere** (`Vault` `request`) | `requests.rs` | The person types a value; an agent can ask, never answer | waits |
| A16 | **An agent's proposal to change where a login is offered** | `proposals.rs` | A site, realm or proxy on a login the agent did not make | waits 7 days |
| A17 | **Which Vaults are open to which agents** (the Vault's agents setting) | `vaults.rs` (`entry_usable`) | Which agents may use any entry in a Vault at all | a setting |
| A18 | **A model route's key; a setting's `vault:` key; a connector account's key** | `route_key.rs`, `setting_key.rs`, `account_key.rs` | srv's own outgoing request, never an agent. Approved when the route, setting or account was made; recorded at most every few minutes per agent and entry | not asked at use |
| A19 | **A harness's missing key** (DeepSeek Harness) | `acp_dsh_key.rs` | Written into the harness's own store from the Vault when held; otherwise the in-pane request of A15 | in-pane card |

Two earlier decisions already point this way: agents add and edit entries with no card, bounded by a pace (`pace.rs`) and visible as *changes to look at*, and the Vault list itself is found by agents (`Vault list`) with no value in it.

## 3. The new rule

**An agent's use of a secret goes ahead with no card, no countdown and no `Always`, as long as it states a reason, is within its pace, and the destination is allowed (section 5). Every use is a record row.**

For each point above:

- **A1, A2, A5, A7:** no card. The call carries a **reason** (required; a call without one is refused with "say what this is for"). The host types the value or srv places it, and the History row is written *before* the value moves, with the entry, the agent, the host, the reason, the task number if the agent gave one, the site and field, or the command's first word and where it runs. A failure is a row too.
- **A3, A4:** the lease and its card go away: signing in with a login is just A2, and the code step is a use of the same login. The *Accounts agents can use* list stays as the place the person turns an agent off (section 6). The `test-account` tag stays only as a label for the record and for the Settings that say where tests sign in.
- **A6:** an agent may add itself to a login's profile (the `shared` field) as a use. The login is still used only on the sites it was saved for. A person's `person-only` tag (below) still holds it back.
- **A8, A18, A19:** unchanged. They are already decided by the Vault's agents setting, the route or the account.
- **A9 (drones):** the same rule, with the same reason and record, but a drone's use is **bound to its site**: a key saved for a site or service is sent nowhere else. This is the one place today where silence was a no for a good reason (nobody watches a drone); the guard moves from "a person answers" to "the destination is bound and every use is noticed".
- **A10:** an import goes ahead with a reason and a record row. The AWS read it uses already needs its own escalation (a stated reason and a role that grants it), and that remains the gate on the other service.
- **A11:** the "not yet seen" rule stops asking. The use is recorded as *of a value an agent set*, and shows in the person's *changes to look at* with the **Undo** that already exists.
- **A15, A16:** unchanged (section 4).
- **A12, A13:** unchanged by this spec (decision D2). They are not a use of a stored secret: they make or change an account on the person's behalf.
- **A14:** unchanged (decision D1). Cards, IDs and bank accounts remain a person's yes.
- **A17:** unchanged: the person still chooses which Vaults an agent can reach.

**A model route's binding on an api-key is held, like a site of another domain.** A runner may use an api-key by name only when it is bound to the route (the tag `route:<route id>`, or a label that starts with a key label the route or harness finds its key by). An agent's `Vault update` that would newly add such a tag, or rename the entry to such a label, leaves that part unmade and files it as `vault_route_bind`: the super agent reviews it, the person can veto its countdown, and it is recorded. The rest of the change is made at once. Removing a binding is free.

**The `person-only` tag.** The existing `master` tag (never leased) becomes the way a person keeps one entry behind a card: an entry tagged `person-only` (the `master` tag keeps meaning the same) asks every time, exactly as today. It is how a person says "this one is not for agents to use alone", and it works for any kind. No "Always" is offered for such an entry and silence on its card is a no; putting the tag on, or taking it off, ends the entry's grants and remembered sign-in. An entry that can't be read keeps its card: nothing about it goes ahead on silence or an earlier "Always".

## 4. What stays a person's step

- **A request for a credential that exists nowhere** (`Vault` `request`): a new account, or a value only the person holds. An agent searches the Vault, then the stores it is allowed to import from, before it asks.
- **Second-factor codes the Vault cannot compute, passkeys, captchas and payments.** The built-in authenticator already computes the codes of a seed the Vault holds.
- **Deleting a secret**, **emptying or deleting a Vault**, and **undoing or accepting** an agent's change.
- **Turning a Vault open to an agent** (A17) and, if one is added, the **Vault lock**.
- **A person's Personal browser profile** is never a container agent's.
- **The unseen-value guard on sign-ups** (A12) and **password changes** (A13) as in D2.

## 5. Guardrails that are not a person's yes

The card was also the only thing that stopped a misled agent. The replacements:

1. **The destination is checked, not asked.**
   - A login is typed only into the exact site (origin) it was saved for, as `Browser signin` does today. A fill with a `vault` entry that records a site or service goes only to that site, in the frame the host reads, never the page the agent names.
   - An entry that records no site (a plain API key) has no destination to check. For it the guard is the record, the pace and the notice below, and decision D3 asks the person whether to require a site for any entry an agent uses in a command.
2. **A pace for uses**, like the one for adds and edits (`pace.rs`): uses per agent per hour, per entry per hour, and distinct new entries per hour. A call over the budget is refused at once with the time it has room again, and the refusal is a record row. The budget resets by itself.
3. **A notice on unusual use**, shown in the Vault as a quiet strip and in the entry's History, never as a card: an agent's **first use of an entry**, a **burst** (several uses of one entry in a short time), a use from **another host** than before, and a use of an entry the person has **never opened**. A notice carries *Turn off for this agent* and *This is fine*.
4. **Turning an agent off.** One action stops an agent from using any Vault secret (and a second stops it for one entry). It takes effect on the next call and is a row. This is the list *Accounts agents can use* made general: it now lists every agent that has used a secret recently, with its last use, how many, and the switch. It wins over every earlier yes: an "Always", a remembered sign-in or an Auto-approve does not count for an agent that is off, and an "Always" given before does not count again when it is turned back on.
5. **The record cannot be edited.** History rows are hash-chained and the Vault says when the chain breaks; a use is written before the value moves, so a use that happened always has a row.
6. **Reasons are visible.** A row shows the agent's words, or "(no reason given)", and the person can read the whole trail for an entry.

**What the guards are for.** The pace, the notice, the `person-only` tag and the switch bound how fast uses go and make each one visible; a key that records the service it was made for is bound to it wherever a destination can be checked (a fill, a sign-in, a drone).

## 6. Container agents and agents on other hosts

- **Container agents** have the same rule. The host brokers each use: the value goes from the sealed row to the host's process or request, never into the container, and a container's browser panes use its own profile, never the person's Personal one. A use that would write on or run something on the host (a command on the host) is the exception the container rules already name, and still refused there.
- **Agents on other hosts** (LAN) ask the host that holds the Vault, as themselves. The row records the host. A grant to an agent never syncs to another machine (existing rule); with no grants there is nothing to sync, which makes the other machine's behaviour the same without extra state.
- **Cloud and shared Vaults:** a Vault shared across the person's machines keeps its entries sealed; a use on any machine writes its row on that machine, and the existing sync of the activity log carries it.

## 7. Docs, Global Memory and the app text

- The user docs describe the current rule only (alpha): a short page, "Agents and your Vault: what is asked and what is recorded".
- The Global Memory entry "Credentials: find them yourself" and the operator-config line about sharing a login ("the person approves once") are updated; so is the rule that a login is shared to an agent's own profile (an agent may now share it).
- The Vault pane text, the empty states of *Accounts agents can use*, and the Settings text about *Always* are updated; the *Always* grants already stored stay valid and are harmless, then are dropped by a one-time tidy once no code reads them.
- The spec `SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md` section 5 is marked replaced.

## 8. Tests

- Each of A1, A2, A5, A7, A9 and A10 goes ahead with no card and writes one row with the reason, the host and the site or command.
- A call without a reason is refused and writes a refusal row.
- A `person-only` entry still asks (the existing card path stays covered).
- Over-pace uses are refused with a retry time; the budget slides; a refusal is a row.
- A login is never typed into a site it was not saved for; a fill with a site-bound entry goes only to that site's frame.
- A drone's use of an entry saved for another site is refused.
- Each notice kind fires once, shows in the strip and the entry's History, and is cleared by *This is fine*; *Turn off* ends the next call from that agent.
- No value appears in any row, notice, log line, scrubbed output or agent answer (a regression test over each path).
- A container agent's use leaves nothing in the container; a LAN agent's use writes a row with its host.

## 9. Build split

1. **The decision point.** One `agent_use` function replaces the `vault_ask` calls for A1, A2, A5, A7, A9 and A10: it reads the entry's tags, applies reason, pace and destination checks, writes the row and returns go or refusal. The card path is left for `person-only` entries, A12 to A14 and A17.
2. **Leases retire.** The lease card, the request list and the lease record are removed; the list *Accounts agents can use* becomes the agent list of section 5.4.
3. **Notices and the switch** (the strip, the notice kinds, the per-agent and per-entry off).
4. **Docs, Global Memory and the app text**, with the one-time tidy of old grants.

Each is its own PR, with the docs in the release that ships the behaviour.

## 10. Details chosen (each was a decision; the recommendation is taken)

- **D1. Cards, IDs and bank accounts.** Recommend: they stay a person's yes (A14). They are payment and identity data; the rest of this spec treats uses as routine because the value moves only to the place it belongs.
- **D2. Creating an account and changing a password** (A12, A13). Recommend: they stay asked. They change the world on the person's behalf rather than use a secret already held, and a wrong password change locks the person out.
- **D3. An entry that records no site, used in a command.** Recommend: go ahead with the record, the pace and the notice, and offer the `person-only` tag on any entry the person wants held back. Alternative: require a destination (a host or service) on any key an agent uses in a command, which is stricter and adds a step for the person once per key.
- **D4. Drones.** Recommend: the same rule, bound to the site, since the bound destination replaces the person's yes. Alternative: keep a drone's first use asked.
- **D5. The `person-only` tag.** Recommend: keep it (renaming `master`), since it is the one lever that lets a person hold an entry back without a global switch.
- **D6. Existing `Always` grants.** Recommend: leave them in place, ignore them in the new path, and tidy them once the new rule has shipped.

## 11. Smallest first slice

The decision point (build split step 1) for A1, A2 and A7 only, with reason, record row and pace, behind the existing cards for everything else; then the rest in the order of section 9. It can ship alone and is reversible by one switch (an environment variable, `AGENTMUX_VAULT_ASK_EVERY_USE`) that brings every card back. In this slice a login used on a site it was not saved for, a field in another site's frame, an Incognito sign-in, and the kinds and uses that section 3 leaves asked, still show their card (a refusal for the site mismatch comes with the destination work of step 3). The pace counts 120 uses an hour per agent, 60 per entry and 20 different entries.

**Slice 2 (shares, imports, unseen values).** A login's share goes ahead on the agent's reason and pace when the login is a form login saved for an exact site, is not tagged `person-only`, and the agent asks for itself; a sign-in a site's own prompt is answered with keeps its card. The share of a login an import made goes ahead with the import when the login names no site; a site the agent names for it is filed for review like any site of another domain, and the share is asked for after it is made. A use of an entry whose *value* an agent set and the person has not seen goes ahead and its record line says so; an entry whose site, realm or proxy an agent set keeps its card, because a login used on a place an agent chose is the way a password reaches it. A web use of such a value goes ahead only where the entry is bound (a login's saved site, an api-key's service host); a command is the agent's own to name. The refusals of a share are noted at most a few times an hour per agent, as for a use.

**Slice 3a (leases stop).** A sign-in no longer looks for a lease or counts against one, `Vault lease` makes no lease and answers that none is needed, and the pane's lists of leases and requests are empty. A lease already held is ignored. The one-time code step of a sign-in keeps its card, and silence on it is a no: a code stays the person's step until the operator says otherwise, so a login that held a lease asks for the code each time. The lease code and its card are deleted in the slice that follows, with the agent list that replaces *Accounts agents can use*.
