# SPEC: one account menu on the agent pane's login chip for every harness that has accounts (Copilot first)

**Author:** Hollis@narko
**Date:** 2026-12-18
**Status:** active. Approved 2026-12-18 (D1-D4 as recommended). Building: phase 1 in PR #10437.
**Related:** `SPEC_ACCOUNT_SWITCH_FROM_THE_COMPOSER_NO_BIND_2026_10_26.md` (the chip as the one door; its §3.7 says the
sign-in item for providers other than Claude "is not built"), `SPEC_AGENT_PANE_API_KEY_ACCOUNT_SWITCH_2026_11_16.md`
(Claude API-key accounts tagged API), `SPEC_AGY_MULTIPLE_ACCOUNTS_2026_12_12.md` (agy's isolated sign-ins),
`SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12.md` (the panel that already offers the same menu items).
Code facts were read on origin/main `3e2bdf7113`.

## 1. Ask

Clicking the account (the email or user name) in a Copilot agent pane must work as it does for Claude: it lists that
provider's accounts with a check on the current one, lets the person pick another, and offers to sign in again. The same
control, the same menu and the same wording should hold for every harness that has accounts. This is consistency work on an
existing control, not a new feature.

## 2. The finding: the menu is already generic; the chip is not

The Claude menu is not Claude code. `useAccountBinding.ts` (`onSwitchAccount`) builds it from `menuChoices(accounts,
provider)`, which keeps any signed-in account whose canonical provider matches, and `agent.account.switch` (srv,
`account_episodes/switch.rs`) has no provider branch except API keys. What differs by provider is when the chip is a button
and what it can add:

- **The chip is a button only when** (`useAccountBinding.ts:284`) another valid account of the provider exists, or
  `canSignInAnother` is true, or the agent is signed out. `canSignInAnother` is `["claude", "agy"]` (`:282`, duplicated in
  `unavailable/useAgentUnavailable.ts:131`). So a signed-in Copilot, Codex, Muse or Grok agent with one account renders a
  plain span (`AgentComposerStrip.tsx:411`): nothing to click. Signed out, the same chip opens a menu with only "Log in".
- **"Sign in with another account…" opens `AnotherAccountLogin.tsx`**, which maps only `agy` to its own login panel and
  otherwise opens Claude's. So adding the other providers to the list without changing it would sign Claude in.
- **A second account can be made only from Connectors** for the other providers (`view/accounts/cli-sign-ins.ts`), so the
  menu usually has nothing to list.
- **The label** is `context.email` of the account. Copilot's is its GitHub user name (read from `config.json` by #10175,
  `account_identity_files.rs`), Muse's and Grok's come from their auth files, Codex's is not read at all (`account_email.rs`
  returns none; the row reads `codex-oauth`), Gemini's is not read.
- **The chip does not exist** (status `unknown`) for a provider with no sign-in check: OpenCode, DeepSeek harness; Hermes
  until its first login (`authCheckCommand: []`, `cli_handlers.rs:868`; the chip is added only for a known status, at
  `AgentComposerStrip.tsx:1042`).
- **Where it is.** The login chip is the composer strip's left "auth" slot, below the transcript (`agent-view-layout.tsx:362`,
  `_composer-strip.scss:532`). The pane header shows no email or user name today. See D1.

## 3. Every harness

"Today" is what the chip shows signed in and when it is a button. "Switch" is whether `agent.account.switch` (relink, new auth
env, restart with `--resume`) can serve it. All accounts of the OAuth-class providers are `oauth_config_dir` accounts with a
folder of their own (`auth_dirs.rs`), so they coexist.

| Harness | Today | Account source and login | Switch in place? | Missing |
|---|---|---|---|---|
| **Claude** | email (`.claude.json`); button always | per-account `CLAUDE_CONFIG_DIR`; `claude auth login`, code pasted; also Anthropic API-key accounts tagged API | yes | nothing; this is the model |
| **Codex** | "Logged in", no email; button only with a second account | per-account `CODEX_HOME` (`auth.json`, file store forced); `codex login`, link or device code | yes | email (read it, §4.4); sign-in-another; always a button |
| **GitHub Copilot** | GitHub user name; **not** a button with one account | per-account `COPILOT_HOME` (`config.json` names the user); token in the **OS keychain**, not the folder; `copilot login --device-code`, no paste | yes, if the keychain keeps two users apart (see V1) | sign-in-another; always a button; keychain check |
| **Muse** | `user_email` from `muse/auth.json`; button only with a second account | per-account `XDG_CONFIG_HOME`; `muse login`, link plus code, piped | yes | sign-in-another; always a button |
| **Grok Build** | newest email from `GROK_HOME/auth.json`; button only with a second account | per-account `GROK_HOME`; `grok login --device-auth` | yes | sign-in-another (Connectors already adds one); always a button |
| **agy** (Antigravity) | account email, with personal or workspace; button always | isolated `--gemini-dir`; `agy acp --login`, code pasted | yes | the machine's own `~/.gemini` sign-in has no row (the agy spec §7): out of scope here |
| **Gemini CLI** | "Logged in", no email | per-account `GEMINI_CLI_HOME` | yes | none planned: superseded by agy, not offered to new agents |
| **Kimi** | none | retired (`retired-providers.ts`) | n/a | none |
| **Hermes** | no chip until a login; then "Logged in", no email | one sign-in for the whole machine (shared `HERMES_HOME`; each agent's profile reads the root `auth.json`); Nous Portal device flow | **no** | §4.5 |
| **OpenCode** | no chip (no check command) | one sign-in per machine (`XDG_DATA_HOME`); `opencode auth login` in a terminal | **no** | §4.5 |
| **Pi** | "Logged in" via `pi --list-models`; button only when signed out | one shared `PI_CODING_AGENT_DIR`; four login choices | **no** | §4.5 |
| **DeepSeek harness (dsh)** | no chip; not OAuth-class | its own key, typed in `dsh web`; no check command; per-agent `DSH_HOME` | no accounts | §4.6 |
| **Routes** (OpenRouter, Bedrock, own endpoint) | "model route", no email | a Vault API key spent through a per-agent gateway token | no account to switch: a route or model is chosen in the runtime dropup | §4.6 |

## 4. Design

### 4.1 One chip, one menu

The chip stays where it is (D1) and stays one component. For every harness with accounts (the OAuth-class providers: claude,
codex, copilot, muse, grok, agy, gemini) it is a button whenever the agent is signed in or out, even with a single account. The
menu is Claude's, unchanged in shape:

1. the provider's signed-in accounts, newest first, the current one checked, each by its label (§4.4) with its quota note; a
   Claude API key tagged API (Claude only);
2. a separator;
3. **Sign in again** (new, §4.3);
4. **Sign in with another account…**, for every provider that can add one (§4.2).

A menu with one account and the two actions is not empty padding: it is the way back in. A pending switch, "Switch now" and
the prep countdown work as they do (they are provider-blind).

### 4.2 Sign in with another account, for every provider that can

- One list, one place: `accountsCanAddAnother(providerId)` beside the catalog (`providers/catalog.ts`), true for claude,
  codex, copilot, muse, grok and agy. `useAccountBinding.ts` and `useAgentUnavailable.ts` both call it; the two copies of
  `["claude", "agy"]` go.
- `AnotherAccountLogin` stops special-casing agy: it opens `ProviderLoginPanel` with `PROVIDERS[providerId]` and the
  provider's brand for every provider, Claude included (the default panel becomes the claude entry). `ProviderLoginPanel`
  already runs the catalog's login (`runProviderLogin`: a per-account folder, the captured link, a pasted code for Claude and
  agy, a device code for Copilot and Grok, link plus code for Muse); each provider's panel is the one Connectors' "Connect"
  already uses, so the login code itself is not new.
- On success the panel returns the new account's id and the agent switches to it now or after its turn (existing
  `switchToNewAccount`).
- This panel is the pane modal the operator already named as one to keep (the sign-in flow a person works through inside the
  pane). No new modal: the menu is a context menu and the failure surfaces stay panels (D2).

### 4.3 Sign in again

"Sign in again" re-runs the login for **the current account's own folder** (a reconnect, as agy's `mintsAccountDir` already
distinguishes add from reconnect), so the agent keeps its account and its label, and refreshes the credentials that were
refused or have expired. It goes through `runProviderLogin`, the one path the failure row uses (`status.relogin`), with the
chip's click as its anchor.

- It is always in the menu, because a refused or expired sign-in is not always detected before the person notices
  (`account_refused` failures do not turn the chip to "Not logged in"; only an `auth` failure does, `agent-pane-state/types.ts:185`).
- When the chip already reads "Not logged in", the menu leads with it, as today's "Log in" does, and the wording is "Sign in".
- The failure row and the unavailable panel keep their own buttons; they call the same function.

### 4.4 Labels

The account's label is the same everywhere it is named: the chip, the menu, Connectors, the switch notice
(`accountLabel`/`chipLabel`). Per provider: Claude and agy, the email; Copilot, the GitHub user name; Muse and Grok, as #10175
reads them; **Codex, new:** read the address from the account's `auth.json` (the `id_token`'s `email` claim; the token is
decoded locally for its payload only, never verified or logged, and not kept anywhere new) in `account_identity_files.rs` beside
the Muse/Copilot/Grok readers, and add `codex` to `NAMED` in `account-unknown.ts` so an unreadable one says "Codex account
(email unknown)" and not "Logged in". Two accounts with one label stay one account per email as `SPEC_ACCOUNT_SWITCH...` §3.3
decided (merged); not changed here.

### 4.5 Harnesses with one sign-in per machine (Hermes, OpenCode, Pi)

These cannot switch in place: their agents read one shared sign-in, so there is only one account and no `oauth_config_dir`
row, and signing in "as someone else" would replace the sign-in of every agent of that harness on the computer. The menu for
them is a single honest item set, shown when the chip exists (Hermes after login, Pi; OpenCode has no check command, so no chip,
as today):

- the row "Signed in on this computer", checked, not switchable;
- **Sign in again**: the existing login (Hermes' choice, Pi's four choices), with one line under it: "This replaces the
  sign-in for every <harness> agent on this computer."

Switching in place for them would need a per-account home (Hermes already has per-agent profile folders that read the root
sign-in), an OAuth class entry and an email reader each. That is a separate piece of work and is listed in §8, not built here.

### 4.6 No accounts (DeepSeek harness, routes)

A harness with no account concept gets no account menu and its chip is unchanged (dsh shows none; routes show "model route").
The way to change what a route agent spends is the runtime dropup's route and model rows, which exist. A route's key is a
Vault entry, not an agent account. The menu does not pretend otherwise. Giving dsh a sign-in check so it has a chip at all is
§8.

### 4.7 Where it is built

Frontend, mostly: `providers/catalog.ts` (the one list), `useAccountBinding.ts` (`canSwitchAccount`, the two actions, the Tier B
variant), `useAgentUnavailable.ts`, `AnotherAccountLogin.tsx`, `AgentComposerStrip.tsx` (always a button when the menu has an
item), `account-unknown.ts`, `en.json`. srv: Codex's identity reader only. `agent.account.switch`, `refresh_auth_env` and the
restart need no change (they key on the provider's `auth_config_dir_env_var`).

## 5. Phases (each its own PR with a changeset; look check on macOS and Linux for the chip and the menu)

- **P1, Copilot (the operator's case):** the shared list, `AnotherAccountLogin` made generic, the chip always a button, "Sign
  in again", tests. Claude's behaviour is unchanged. **Built (PR #10437) without Copilot's "Sign in with another account…"**:
  that row waits for V1 and is turned on by adding Copilot to the one list (`providers/add-another-account.ts`) in a small PR
  after the check.
- **P2, Codex, Muse, Grok:** Codex's address reader and `NAMED`; their panels checked on a real login each; tests.
- **P3, one-sign-in harnesses:** the §4.5 menu for Hermes and Pi.
- User docs (accounts page in the agentmux-docs repository, not in this one): a separate small PR there with P1.

## 6. Verification before and during the build

- **V1, Copilot keychain isolation (blocks P1).** The token is in the OS keychain, not in `COPILOT_HOME`
  (`cli_login_marker.rs:5-9`), and the repo has no code showing two homes keep two users apart. On a testbed host with two
  GitHub test users: log in once per home, check both `config.json` files, run an ACP `session/new` in each, then log the
  second one out and check the first still works. If the keychain entry is shared per machine, Copilot joins the §4.5 group (one
  sign-in per machine) and the menu says so; the rest of P1 is unchanged. This is a one-shot check of the build, not a lab.
- **V2, Codex `auth.json` carries an `id_token` with an `email` claim** for ChatGPT-plan sign-ins; an API-key sign-in has none
  and shows "Codex account (email unknown)". Confirm on one real file.
- **V3, each panel on a real login** (Codex link or device code, Muse link plus code, Grok device code): the same
  `runProviderLogin` Connectors uses, but the pane-scoped panel is new for them.

## 7. Tests

- Frontend: the chip is a button for each OAuth-class provider with one account and renders the menu (current checked, both
  actions); a signed-out chip leads with "Sign in"; `accountsCanAddAnother` is the one list both call sites use; Tier B menu
  shows the one row, the replace warning and no switch; dsh and route agents get no menu; `AnotherAccountLogin` opens the
  provider's own panel for each of claude, codex, copilot, muse, grok, agy.
- srv: Codex identity from a fixture `auth.json` (email present, no email, API key); an unreadable file is none, never a panic;
  existing switch tests unchanged.
- Existing: `useAccountBinding.test.ts`, `AgentComposerStrip.test.tsx`, `agent-view.wiring` snapshots.

## 8. Not in this spec (follow-ups, one line each)

- Per-account homes so Hermes, OpenCode and Pi can switch in place.
- A sign-in check for OpenCode and dsh so they have a chip at all.
- Adopting the machine's own agy sign-in as a row (the agy spec's §7).
- Gemini: superseded by agy; no work.

## 9. Decisions for AgentX

- **D1. Where the control lives.** The login chip is in the composer strip, below the transcript, not in the pane's title
  header (the header shows no account today). Recommended: keep it there, one component, and make it a button everywhere; moving
  it would be a layout change on every agent pane. If the operator meant the title header, say so and it becomes a separate
  task.
- **D2. Sign-in is a pane modal, as Claude's is.** Recommended: keep it (the sign-in flow the operator named as the kind to
  keep); everything else is a menu. Alternative: draw the panel inline in the pane, as the unavailable panel does, which is
  more work for the same result.
- **D3. "Sign in again" always in the menu**, not only after a failure. Recommended (a refused sign-in is not always detected).
- **D4. If V1 fails, Copilot ships as a one-sign-in harness** (§4.5) rather than not shipping the menu. Recommended.

## 10. Risks

- Switching restarts the agent (`--resume`); the busy test and the queue are the existing guard.
- A shared-keychain surprise (V1) would let a "sign in with another account" replace the current user's token: that is why V1
  gates P1.
- Duplicated lists drift: the single `accountsCanAddAnother` and a test over `PROVIDERS` is the guard.
