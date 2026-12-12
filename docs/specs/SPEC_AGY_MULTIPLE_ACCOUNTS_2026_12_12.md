# SPEC: Antigravity (agy) agents get accounts, as Claude Code's do

**Author:** Jory@narko
**Date:** 2026-12-12
**Status:** active. Approved 2026-12-12 (D1 to D4 as recommended). Q1 and Q2 were checked with agy 1.5.30 on 2026-12-12 and changed §3.1 (see §5); building under task #49920 (§7 says what was built).
**Related:** `SPEC_ACCOUNT_SWITCH_FROM_THE_COMPOSER_NO_BIND_2026_10_26.md` (the composer chip this reuses), `SPEC_COMPOSER_ACCOUNT_SWITCH_AND_JEKT_HEIGHT_CAP_2026_09_26.md`, `SPEC_AGENT_PANE_API_KEY_ACCOUNT_SWITCH_2026_11_16.md`.
Code facts below were read on origin/main 0862c0abd (v0.60.71 line).

## 1. Ask

Every Antigravity agent runs on the one Google sign-in in the person's `~/.gemini`, so when that plan's usage limit is reached, all of them stop together. A person should be able to add a second and third Google account for agy, bind each agent to one, see which account an agent is on in the composer and change it from there, and have a limited agent move to another agy account, as they can with Claude Code.

## 2. What exists today

- **agy is not in the account model.** `provider_class("agy")` returns `None` (`identity/resolver/provider.rs`; only claude, codex, gemini, copilot, grok and muse are OAuth). So an agy agent gets no account folder, no secret, no spawn gate, and no candidates in the account picker.
- agy's home is `~/.gemini` and moves only by a flag, `--gemini-dir=<dir>` (`providers/agy.rs`, `blockcontroller/agy_home.rs`). There is no environment variable for it. The catalog and the provider config name `AGENTMUX_AGY_HOME` as the "account folder" variable, but nothing sets it: `agy_home.rs` only reads it (for the API-key case, which makes a per-agent folder under it).
- agy's sign-in order today (`agy_signin.rs`): agy's own sign-in (`agy usage` succeeds), else Google Cloud credentials on the machine (`AGY_ADC_AUTH=true` with a project, billed through Vertex), else the sign-in panel (`agy acp --login`, in a terminal).
- The Claude machinery to reuse: an `IdentityAccount` row with `SecretRef::OAuthConfigDir { dir }` and `context.email`; `compute_and_ensure_account_dir` makes `<identities>/<account id>/<provider dir>` and the launch sets the provider's config-dir variable (`identity/auth_dirs.rs`, `identity/resolver/inject_steps.rs::inject_oauth`); the binding is a link row (`AgentIdentityLink`); `agent.account.switch` and the failover episodes (`server/account_episodes/`) move an agent between signed-in accounts of one provider; the composer chip (`AgentComposerStrip.tsx`: `authEmail`, `canSwitchAccount`, `onSwitchAccount`) is provider-generic, and its candidate list (`bind-account-candidates.ts`) is what filters agy out today (it needs an `oauth_config_dir` secret).
- A limit is classified generically (`agents/failure_rules.rs`, class `usage_limit`), but a reset time is read only from Claude's rate-limit event and from Codex-style text (`agents/limit_reset.rs`); there is none for agy. Usage bars exist for Claude only (`account_usage.rs::reports_usage`).

## 3. Design

### 3.1 An agy account is an isolated agy home

An account is an `IdentityAccount` of provider `agy` with `OAuthConfigDir { dir }`, where `dir` is `<identities>/<account id>/agy`: a folder that is agy's whole home for that account. Nothing in it is shared with `~/.gemini`. agy has no environment variable for its home, so the folder is passed as `--gemini-dir=<dir>` in the launch arguments, the way `agy_home.rs` already does for the API-key case. (`AGENTMUX_AGY_HOME` stays the name for "the account's folder" in the launch environment, now set by the account injection, so `agy_home.rs` keeps working.)

**Checked with agy 1.5.30 (2026-12-12):** by default agy keeps its sign-in in the operating system's credential store (a "keyring"), not in its home folder: a fresh `--gemini-dir` folder on a signed-in machine came up signed in as the same person. So the folder alone does not isolate an account. agy has a switch for this, `AGY_CLI_FORCE_FILE_TOKEN_STORAGE`: with it set, the same fresh folder came up signed out ("Authentication required", Google sign-in offered), so the token is kept in the folder. Every launch and every sign-in of a bound account therefore sets `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` as well as `--gemini-dir`. An agent with no bound account is launched as today (keyring, the machine's sign-in). `--gemini-dir` is a flag of `agy acp` only (`agy usage` and `agy login` do not take it), so the sign-in is `agy acp --login --gemini-dir=<dir>` and the check is an `agy acp` `initialize` plus `session/new` in that folder.

Two code changes make agy an OAuth-class provider: add it to the OAuth arm of `provider_class` (and to the frontend catalog's `authType`, which a test pins to the backend set), and give `inject_oauth` the one agy-specific step: instead of setting a config-dir variable, put `--gemini-dir=<dir>` in the arguments (the launch already has a place for agy's, `agy_home::launch_args`).

### 3.2 Adding an account

"Add another Google account" in the account list (and "sign in to another account" in the composer menu) runs the sign-in that QTest verified (`agy acp --login`, in a terminal, or the panel's Log in) with `--gemini-dir=<new account dir>` added. The account is created `unknown`, becomes `ok` when `agy usage` (run with the same flag) succeeds in that folder, and takes its label from the Google email when agy gives it (see open question Q1), else "Google account N".

### 3.3 Binding

- At create: the New Agent form and `Agents create` (`account` field) take an agy account, as for Claude. With no account named, an agy agent keeps what it has today (the machine's `~/.gemini`, else the cloud credentials), so nothing changes for anyone who adds no account.
- Later: the composer chip, as for Claude (§3.5).
- The person's own `~/.gemini` can be adopted as the first account ("This computer's Google sign-in") by pointing an account at it. That is the only account whose folder is not under the identities folder, and it is created only by an explicit click, never automatically.

### 3.4 Limits and moving

- Detection: agy's own usage-limit text is already classified `usage_limit`. Add a reset source for it in `limit_reset.rs`: agy reports when the limit lifts (the 2026-12-12 case showed several days), parsed like Codex's. Until that is parsed, "limited" shows with no time.
- Moving: once an agy account is OAuth-class, `account_episodes` failover and `agent.account.switch` already move a limited agent to another signed-in account of the same provider, restart it with `--resume`, and honour the opt-out setting. No new machinery.
- Usage bars (`reports_usage`) stay Claude-only in the first slice; `agy usage` may later feed them.

### 3.5 Composer

The composer chip is provider-generic and already shows the signed-in email and, when `canSwitchAccount`, opens the switch menu (switch to another account, or sign in to another). It needs no new component: it works for agy as soon as agy accounts are OAuth-class and the chip's email comes from the account row. Not verified: the exact menu items in `agent-footer-state.ts`; the build confirms them and reuses them as they are.

### 3.6 Container and headless

- Container agy: refused up front (PR #9886; there is no agy in the image). Accounts therefore concern agents on the computer only, in the first slice and until agy has a container copy.
- Headless (no desktop): the sign-in needs a terminal (`requires_login_tty`), and agy's login has no URL-only mode; adding an account on a headless host therefore uses the terminal login, or the Google Cloud route (below). Not changed here.

### 3.7 AGY_ADC_AUTH (Vertex) and the sign-in order

A Cloud route is not a person's login and is not an account in this model: it stays the machine's Google Cloud credentials plus a project, and keeps its place in the order. The order becomes: the agent's bound account; else the agent's own hand-set `GEMINI_API_KEY` / `AGY_ADC_AUTH` / project (left alone, as now); else the machine's `~/.gemini` sign-in; else Cloud credentials; else the panel. An agent bound to an account is never silently moved to Cloud billing; it fails like a limited Claude account does and the person decides.

## 4. Decisions to confirm (recommended answer first)

- **D1:** an agy account is an isolated agy home passed by `--gemini-dir` (recommended) versus a profile inside one shared folder (agy has no profile concept; rejected).
- **D2:** an agent with no bound account keeps today's behaviour (recommended), versus auto-creating an account for `~/.gemini` on first start (changes existing agents; rejected for the first slice).
- **D3:** failover between agy accounts uses the existing Claude failover and its setting (recommended).
- **D4:** Cloud (ADC) stays outside the account model (recommended).

## 5. Open questions

- **Q1 (answered in part):** agy keeps its sign-in in the OS credential store unless `AGY_CLI_FORCE_FILE_TOKEN_STORAGE` is set; with it, a fresh folder is signed out (§3.1). Still to confirm with a real Google sign-in on a test host: the file the token lands in, and where the signed-in email can be read (agy's own log prints it: `applyAuthResult: email=...`). If it cannot be read cheaply, the label is "Google account N".
- **Q2 (answered in part):** a second folder with file storage starts signed out, with no leakage from the machine's sign-in. Still to confirm: `agy acp --login --gemini-dir=<dir>` in a terminal and in a headless terminal.
- **Q3:** agy's limit text and whether it carries a reset time (for §3.4); left for after the first slice, which shows "limited" with no time.

## 6. Smallest first slice, and what it costs

Included: agy becomes OAuth-class (backend and catalog); `--gemini-dir` injection from the bound account; "Add another Google account" using the existing agy login with the flag; bind at create; the composer chip works as is; failover and switch work because they are generic. Excluded: usage bars, the reset-time parser (limited shows with no time), the adopt-`~/.gemini` button, container.

Estimated cost: one build PR, medium: about 150 lines of Rust (class, injection, login argument, tests), a few catalog and form lines, and tests next to each. Risk: low for existing agents (no bound account means nothing changes); the unknown is Q1 to Q3, so the first build step is a half-hour check with the real agy. The project is in feature freeze before beta; this slice adds no new surface beyond the account list and the existing composer menu, and can wait for the freeze to lift if the operator prefers.

## 7. As built (task #49920, 2026-12-12)

Changes from the design above, found while building:

- **The token file is known** (checked by QTest on narko with agy 1.5.30): with `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` agy writes its sign-in to `<folder>/antigravity-cli/antigravity-oauth-token` (its layout is not read: a non-empty file is signed in). The signed-in email is the `applyAuthResult: email=...` line of the login log in `<folder>/antigravity-cli/log/`. So the readiness check is the same file probe as grok's and muse's (`cli_sign_in_files`), not an `agy acp` start. (Q1 and Q2 closed.)
- **agy takes accounts but its account is optional.** `provider_class("agy")` is OAuth-class, but the spawn gate that refuses an OAuth provider with no bound account does not apply to it (`account_is_optional`): an agent with no account keeps the machine's sign-in, as before. The frontend catalog keeps `authType: "cli-managed"` (the launch flow must not demand an account); the catalog is therefore not changed, and the parity test names agy as the one provider that is OAuth-class in the backend only.
- **An env that is an account's names the folder and carries the switch** (`AGENTMUX_AGY_HOME` plus `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`); an env with the folder alone is the machine's default folder or the API-key case and is treated as before.
- **Sign-in paths:** the composer chip's "Sign in with another account…" now opens the Google sign-in for an agy agent (Claude's panel for a Claude agent), and the Accounts view's Connect for agy makes a folder of its own. An agy agent's own sign-in panel is unchanged (the machine's `agy login`). There is no Antigravity tile in the Connectors gallery yet.
- **Not done:** the reset-time parser, usage bars, adopting `~/.gemini`, container agy, and a gallery tile.

Agent: Jory@narko
