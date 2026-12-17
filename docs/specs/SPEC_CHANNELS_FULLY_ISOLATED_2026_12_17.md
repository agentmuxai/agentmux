# SPEC: Channels fully isolated: nothing shared between channels, one explicit import instead

**Date:** 2026-12-17
**Status:** active. Approved with the decisions in section 10 as recommended. Build in slices (section 11); slices 1 and 2 in #10369.
**Author:** Mirin
**Supersedes, if approved:** `SPEC_SHARED_AUTH_ACROSS_CHANNELS_2026_10_03.md` (the shared-auth default) and the
cross-channel half of `SPEC_CROSS_CHANNEL_AGENT_PERSISTENCE_2026-06-13.md`.
**Builds on:** `SPEC_DATA_CHANNELS_2026_05_24.md`.

## 0. Summary

A channel becomes a complete, separate AgentMux: its own accounts, Vault, Global Memory, agent definitions, agent
history, browser and provider login folders, keychain entries and cloud sign-in. Nothing a channel reads or writes
is live-shared with another channel. Moving data from one channel to another is one explicit, consented, one-time
**import** that copies and never links.

Why: shared sign-in was a way to avoid logging in again after every upgrade, when data lived per version. Since data
channels, `stable` spans upgrades, so sharing now only connects channels that should be independent. A channel must also be
able to run against a different cloud environment with none of its state reaching another channel.

The design keeps the change small by one decision: **`stable` keeps the paths and keychain names it has always had.**
`~/.agentmux/shared/` becomes, in meaning, `stable`'s own data. Nothing of `stable`'s is moved, renamed or rewritten,
so there is no data-loss window and an older build still finds everything. Every other channel is fully under its
own `channels/<channel>/` folder and its own keychain names, and never opens `shared/` for user state.

This is a **safety fix that removes mechanisms** (the isolated-auth flag, the shared-auth default, two adoption
paths). One part is a new surface: the import. It ships first as a command and MuxAPI action with no window UI, so
the freeze exception it needs is small (section 9).

## 1. Inventory: what a channel shares today

Read from `crates/common/src/data_paths.rs`, `crates/srv-core/src/registry/paths.rs`, the storage modules and the
two specs above. "Today" is the shared-auth default (#4281) in which `AGENTMUX_ISOLATED_AUTH` is off. Rows marked
*not verified* were not read to the end.

The authoritative list of every source file that reaches the shared folder is `docs/shared-paths.json`, checked in CI by
`scripts/check-shared-paths.mjs`. This build gives each entry a `scope`: `host` (machine-wide, and its folders must be on
`HOST_COORDINATION` in `crates/common/src/data_paths/state_scope.rs`) or `state` (a channel's user state). The tables
below were read from the code first and are checked against that list as each slice lands.

### 1.1 User state that is shared, and moves to per channel

| What | Where it lives today | Holds | Read by | Target |
|---|---|---|---|---|
| Identity store | `shared/store.db` (per channel only with `AGENTMUX_ISOLATED_AUTH=1`: `<channel>/identity-store.db`) | Accounts, memory bundles, drones, native memory, the Vault's rows (entries, history, grants), connector token rows, the Kanban tables (boards and their `readable` consent), people, agent credentials, cloud sign-in rows | Every channel's srv | Per channel |
| Provider login folders | `shared/identities/<bundle>/<provider>/...` | Provider CLI logins and sessions set up by AgentMux | Agents of any channel | Per channel |
| Provider default config and auth dirs | `shared/providers/<provider>/` | The default provider home an agent runs with | Agents of any channel | Per channel |
| Agent definitions | `shared/agents/definitions/` | Each agent's definition | Every channel | Per channel |
| Agent instance registry | `shared/agents/registry/` | Named instances and resume state | Every channel | Per channel |
| Agent transcripts and leases | `shared/agents/transcripts/`, `shared/agents/leases/` | Conversation history; who holds an agent | Every channel | Per channel |
| Conversation history under the identity dirs | `identity_history_dir`, always the shared path (`data_paths.rs`) | Provider conversation history kept reachable across channels | Every channel | Per channel |
| Global Memory | Scope `shared`, or `channel:<id>` when auth is isolated (`backend/memory/global_record.rs`) | Shared entries | Every channel's agents | Scope `channel:<id>` for every channel; `stable` keeps `shared` as its scope name |
| Hermes per-agent homes | `shared/profiles/` (`hermes_home.rs`) | Each Hermes agent's home | Agents of any channel | Per channel |
| Jekt audit log | `shared/audit/jekt-audit.jsonl` | Message metadata | Every channel | Per channel |
| Headless file secret store | `shared/secrets/` (a machine with no keychain) | The Vault key and connector secrets as owner-only files | Every channel | Per channel |
| Pre-migration backups | `shared/backups/pre-migration-<ver>-<ts>/` | Store snapshots | Launcher and srv | Per channel |
| Browser credential entries | The identity store (`identity/browser_credential_store.rs`) | Saved browser sign-ins | Every channel | Follows the identity store |
| Agent browser profiles | Under each srv's own data directory (`streamed_browser/chromium.rs`) | Browser state | That srv only | Already per instance; *other browser profile paths not verified* |

### 1.2 Keychain items that are not keyed by channel

The OS keychain service is the constant `agentmux` (`identity/secret_store.rs`). Account names, from the code:

| Account name | Holds | Today | Target |
|---|---|---|---|
| `vault-key` | The one key that seals the Vault's secret parts (`backend/vault/seal.rs`) | One for every channel | `stable` keeps `vault-key`; every other channel `vault-key:channel:<ch>` |
| `connector-token-v1:<account>`, `connector-client-v1:<provider>` | Sealed connector tokens and client secrets (`storage/connector_tokens.rs`) | One set for every channel | Same rule: `stable` unchanged, others channel-qualified |
| `muxbus:global`, `muxbus:channel:<ch>` | Cloud sign-in tokens | Per channel since the sign-in spec of 2026-10-08, with a global slot | Per channel only; the global slot stays for `stable` |
| Per-account provider keys | `account_key(...)` entries | Shared with the identity store | Follow the identity store |

### 1.3 Host coordination: stays machine-wide, holds no user state

These tell channels on one machine about each other and about the machine. They are not data of any channel.

| What | Where | Why it stays |
|---|---|---|
| Running-instance records | `shared/instances/` | One record per running srv, so one instance can name and reach another |
| Live reactive presence | `shared/agents/reactive/` | Same-host cross-channel message delivery. This is messaging, not shared state (section 2) |
| LAN instance list | `shared/lan/instances/` | Which instances answer the LAN probe |
| Build slot lock | `shared/locks/` | One cargo build at a time per machine |
| Installed-AppImage record | `shared/` (`common/src/appimage_record.rs`) | A fact about the install, not a channel |
| Single-instance and shared-folder guards | `registry/shared_guard.rs` | Stops a desktop and a headless service running on one folder |

These keep their names. They hold no account, memory, credential, history or agent definition. The build must keep
it that way: a test lists the files in them and fails on any other kind (section 7).

### 1.4 Files the person places by hand

`shared/layouts/` and `shared/workspaces/` (opened by the "open folder" commands in `cef/src/commands/platform.rs`)
are export and import folders: a person saves a layout file, and loads one in another channel by choosing it. That
is already an explicit, per-item copy. They stay.

### 1.5 Outside AgentMux's control

| What | Why it is an exception |
|---|---|
| A harness's own home in the user's profile (`~/.claude`, `~/.codex` and the like), when an agent is run without AgentMux's redirected provider dir | The program owns it, not AgentMux. AgentMux already redirects provider dirs for its own agents; a harness that still reads its own home is shared by the person's choice of harness. The spec states it; it does not fight it |
| A harness's own keychain item (for example the macOS login item some CLIs keep) | Not named by AgentMux. `PLAN_MACOS_CLAUDE_KEYCHAIN_CREDENTIAL_ISOLATION_2026_08_17.md` is the open plan; *not re-read here* |
| Git credentials, SSH keys, the OS user's own files | The person's, not a channel's |
| Cross-channel messages (signed jekt over the loopback, the LAN or the relay) | Messaging between separate instances; each channel keeps its own copy of what it received. It is not shared state |

### 1.6 Amendment found while building: the work store and the machine-wide caches

Reading the store code before the first slice showed four stores, not two, and two groups the inventory missed.

**The four stores** (`crates/srv/src/bootstrap/stores.rs`): the per-version `objects.db`; `shared/store.db`
(accounts, bundles and the rest of the old shared auth, per channel only with `AGENTMUX_ISOLATED_AUTH=1`);
`shared/identity-store.db` (the "permanently global" store: agent-to-account links, bundles, drones, cloud sign-in rows,
per-agent cloud credentials, native memory, the Vault rows, people, and **the work store**); and `work_store`, which is
`identity-store.db` unless the build is a `task dev` one, which keeps its own `work-store.db`.

**The work store is host-level and stays so.** It holds the Kanban queue and boards, Presence claims, coordination posts,
the Jobs ledger and scheduled jobs. Today `stable` and every `local-*` build share it by design, so the work of one machine is one queue.
Isolating the whole identity store file would split that queue. So the rule becomes:

- The work store stays one per machine for `stable` and `local-*` builds, as today. `AGENTMUX_ISOLATED_WORK` (a `task dev`
  build has its own) is unchanged.
- A non-`stable` channel gets its own identity store (every identity and user-state table of 1.1) and opens a second
  handle to the host's work store, the shape `open_work_store` already has. The boards' cloud-read consent lives with the
  boards, in the host work store: a cloud reads a board only through a channel that is signed in, and a non-`stable`
  channel is signed out until the person signs it in to its own account.
- `stable` is untouched: one file holds its identity tables and the host's work tables, as now.
- **Sharing the work store is the exception, not the rule.** A channel bound to a non-production gateway (`staging` or a
  custom host, section 5.1) gets a work store of its own, the way a `task dev` build does: it never sees or claims the real
  queue, Presence claims or scheduled jobs. The work-store choice is therefore: own file for a `task dev` build or a channel on a
  non-production gateway, the host's file for everything else.
- **A board, its tasks and its consent are in one store.** The Kanban schema (`storage/work_schema.rs`) keeps the cards,
  their history, the boards (`db_boards`, with the `readable` consent), pull-request links and media in one set of tables, in
  the work store. So the consent always sits with the board it governs and the tasks under it. The identity tables never hold
  a board.

**Machine-wide caches, host-level:** `shared/cli/`, `shared/tools/` (including `uv`) and `ran-npm` markers (the provider CLI
installs and the tools the person's agents run), the package caches, and the small marks `container-agent-folders/` and
`folder-overlap-choices/`. They hold programs and the person's folder choices, no account, credential, history or memory.
They stay machine-wide with the other host coordination items of 1.3. Task attachments (`shared/task-media/`) stay machine-wide too, because they belong to the board.

**More user state, per channel:** `shared/skills/`, the browser start page, bookmarks and saved browser profile
lists (`backend/browser_*`, `bookmarks_store.rs`), `shared/history/` (the session-meta cache), the native-memory files and
their directory claims (`backend/memory/`), and `shared/projects/` (provider session history). Each follows 1.1: per channel.
The build slice that moves a group reads it first and corrects this list in the same PR.

## 2. Target

**A channel is a complete, isolated AgentMux.** For any channel `C` other than `stable`:

1. Every item in 1.1 and 1.2 resolves under `~/.agentmux/channels/C/` and a keychain account name qualified by `C`.
2. `C` never opens, lists or writes anything under `shared/` except the host coordination items in 1.3 and the
   hand-placed folders in 1.4.
3. A second channel started on the same machine sees no account, agent, memory entry, Vault entry, conversation or
   cloud sign-in of any other channel, `stable` included, until the person imports it (section 4).

**`stable`**: its data stays at the legacy paths and keychain names. In meaning, `shared/` (outside 1.3 and 1.4) is
`stable`'s own data folder. Physically relocating it into `channels/stable/` is an optional later change that this
spec does not need (section 8).

**One resolver.** Today each item has its own function that reads `isolated_auth_enabled()` or calls
`resolve_global_shared_root()` (8 call sites of the flag outside tests, about 20 of the shared-root function). The
build replaces them with one function: `user_state_root(channel)`, which returns the legacy `shared/` for `stable`
and `channels/<ch>/` for any other, and a second, `keychain_name(base, channel)`, with the same rule. Every
caller asks the resolver; a test fails the build if new code names `shared/` directly (section 7).

## 3. Migration on upgrade

Because `stable` does not move, **there is nothing to migrate for `stable`**: its first start on the new build
reads the same files and keychain items. The properties that follow:

- **No data lost.** Nothing is moved, rewritten or deleted for `stable`. A downgrade to an older build reads the
  same files it always did.
- **Rollback.** Revert the build. There is no state to undo for `stable`. For a channel that was created on the new
  build, its folder is its own and is simply left behind (the pruner handles it, section 6).
- **Snapshot first.** The one thing the new build writes for `stable` is the version stamp. As on every schema
  change, the launcher takes the existing pre-migration backup of the identity store
  (`shared/backups/pre-migration-<ver>-<ts>/`) before it opens it. The build adds no schema change to the identity
  store, so the backup is the existing one and a restore is the existing procedure.
- **Existing non-`stable` channels** (`local-*`, `dev-*`, `nightly` and the like) used the shared store until now.
  On the new build each gets a **fresh, empty** store of its own on its first start. Their old view is not deleted:
  it is `stable`'s, still where it was. A channel that already had its own isolated store (a channel run with
  `AGENTMUX_ISOLATED_AUTH=1`) keeps it unchanged.
- **Behaviour change the person will notice.** An agent defined in one channel is no longer visible in another
  (the "cross-channel agent persistence" feature of the 2026-06 spec). A person who runs a second channel and
  wants its agents does the import in section 4. The Swarm still lists other channels as separate instances.
- **Headless service.** The headless service is a channel of its own (`headless`) that today shares `shared/` with a
  desktop on the same machine (`shared_guard::desktop_beside_headless` exists to stop two writers). Decision needed
  (section 10): treat the service as `stable`'s other half (it uses the same folder, still one writer at a time),
  or as a separate channel that starts empty. The first keeps today's behaviour for people who run the service.

## 4. The explicit import

A **one-time copy** from one channel into another, made by the person, with consent, never linked afterwards.

### 4.1 Shape

- **Command and MuxAPI action first, no window.** `agentmux channel import --from <channel> [--accounts] [--agents]
  [--memory] [--vault <filter>]`, and an equivalent MuxAPI action. The command names what it copies, asks for a
  yes (or takes `--yes` from the person, never from an agent on their behalf), copies, and prints what was copied
  and what was skipped. A small card in the new channel's first-run view, with the same four choices, is a
  follow-up that needs the exception in section 9.
- **What can be imported:** accounts (the rows and, for API-key accounts, the key), agent definitions, Global Memory
  entries, Vault entries (by filter), connector connections' definitions. **Never imported, with no option:** the cloud
  sign-in (the person signs in again, in the channel's own environment), WAN keys and instance pins, people's
  cloud-issued ids, the boards' cloud-read consent (the new channel asks again), per-agent cloud credentials.
- **Copy, not link.** Each copied row records `imported_from: <channel>, <time>`. After the copy the two sides are
  independent; a later change on either is not seen by the other. There is no "sync" and no "re-import over"
  (a second import adds what is missing and never overwrites).
- **Consent.** The command shows the source channel's name and the counts per group before it copies. Accounts and
  the Vault are separate yes answers.

### 4.2 Constraints of the import

- **A copied OAuth login can sign the original out.** The shared-auth spec records that the documented failure was
  *copying* a login: a provider that rotates the refresh token invalidates the other copy when either side
  refreshes. AgentMux does not refresh provider tokens, but the provider's own CLI does. So for OAuth-rotating
  providers the import offers "sign in again in this channel" as the default and a copy only on an explicit answer,
  with the risk named. API-key accounts copy safely. *Which providers rotate is not verified here; the build lists
  them from the provider table and tests it.*
- **The Vault is re-sealed.** Entries are sealed with the Vault key of the channel that made them, and the entry id
  is part of the sealing, so a copy is opened with the source key and sealed again with the destination key. The
  import therefore runs where both keys are readable (the same OS user). It writes no plain value to disk.
- **History size.** Importing conversation history copies files that can be large; it is a separate option and
  reports the size first.

### 4.3 Agents' test builds (`task dev`, `task package`)

A test build starts with nothing. It does not copy the person's real accounts. To run agents it needs a login:

- The test account's login is a Vault entry with the `test-account` tag. The import takes a filter,
  `--vault tag:test-account`, that copies only entries carrying that tag and nothing else.
- A launch for tests may pass `--import-test-account` (an explicit flag on the launch command, never a default),
  which runs exactly that filtered import once, silently, because the person who typed the command gave the
  consent by typing it. A launcher that does not pass flags on to the server sets `AGENTMUX_IMPORT_TEST_ACCOUNT=1` instead, which
  every server it starts inherits. Provider logins still need their own sign-in or an API-key account.
- A machine's channels can import only from a channel on the same machine and OS user; there is no import across machines in this change (section 8).

*Open: whether the test account's provider logins should also be importable by tag. See section 10.*

## 5. What it removes or simplifies

| Removed or simplified | How |
|---|---|
| `AGENTMUX_ISOLATED_AUTH` and the shared-auth default | Every non-`stable` channel is isolated by construction. The flag and `isolated_auth_enabled()` are removed, as are the 8 call sites and the migration code that adopts accounts from a predecessor channel |
| `AGENTMUX_ISOLATED_SETTINGS` | Settings are isolated for every channel except `stable` already; the flag is no longer needed. `stable`'s settings stay global as they are |
| The adoption pass (`adoption.rs`: accounts, Global Memory and native memory carried from predecessor channels at boot) | Replaced by the explicit import. `memory/adopt.rs` is a different feature (an agent offered the memory folders of its earlier accounts) and stays |
| "(missing account)" tiles | The account links are per channel now, so a link never names an account in another channel |
| The channel-pruner's credential guard | A channel's credentials are in its own folder, so deleting a channel deletes only its own |

### 5.1 Environments: one gateway per channel

A channel's cloud state is its own, because the whole store is. A channel on another environment is a channel of its
own, so the cloud rows (sign-in, per-agent credentials, people reached through the cloud, a board's cloud-read consent, the
GitHub connection) need no environment label.

- **One channel, one gateway.** A person who changes `cloud:gateway` inside one channel must not reuse that channel's
  stored cloud rows for another environment. **The gateway is bound to the channel**: the first time a channel signs in to the cloud it records the gateway
  (`production`, `staging` or a host) in its own config. On a later start, if `cloud:gateway` names a different one,
  the channel starts **signed out of the cloud** (it does not use the stored cloud rows), says why in the status bar
  and in `agentmux status`, and tells the person to create a channel for the other environment
  (`AGENTMUX_CHANNEL=staging`) or to clear the channel's cloud state explicitly. Local data is untouched.
  One check and one recorded value stand in for a label on every cloud-tied row.
- **The banner stays.** A channel bound to a non-production gateway shows the existing status-bar label always
  (today it is shown for any non-production gateway).
- **The existing sign-in scoping by gateway** (`gateway::scoped`) stays as a second line of defence; removing it is
  not part of this change.
- **A staging test** becomes: `AGENTMUX_CHANNEL=staging`, `cloud:gateway=staging`, no isolated-auth flag needed.

## 6. Cost: disk and channel growth

Full isolation means each channel keeps its own copy of what used to be shared: identity store, provider login
folders, transcripts. Every `task package` build makes a new `local-*` channel and nothing prunes them yet; with isolation
each of those carries more. Two consequences:

- **The channel pruner (`SPEC_LOCAL_CHANNEL_PRUNER_2026_06_25.md`, draft) becomes necessary**, not optional, for
  `local-*` channels. It is safe now because deleting a channel deletes only its own credentials. It is a
  separate build task; this spec only states the dependency.
- **Per-build channels make the import tedious.** Decision (section 10): name `local-*` channels per branch rather
  than per build, as `dev-<branch>-<clone>` already is, so a rebuild reuses its channel and its import.

## 7. Tests

1. **Resolver unit tests:** for `stable`, `user_state_root` returns the legacy `shared/` and `keychain_name` returns
   the legacy names; for any other channel, each item in 1.1 and 1.2 resolves under `channels/<ch>/` and a
   qualified name. A table-driven test lists every item.
2. **No direct `shared/` access (grep test):** CI fails if new code outside the resolver and the host-coordination
   module builds a path from `shared_dir`, `resolve_global_shared_root` or the string `"shared"`.
3. **Host coordination holds no user state:** a test opens the 1.3 folders in a populated test home and asserts
   that they contain only the expected file kinds.
4. **Two channels on one home:** start two srv instances with different `AGENTMUX_CHANNEL` against one
   `AGENTMUX_HOME_OVERRIDE`; create an account, agent, Global Memory entry and Vault entry in one; assert the other
   sees none of them, and that the keychain (a test secret store) holds separate `vault-key` accounts.
5. **`stable` unchanged:** a populated pre-change `shared/` opens on the new build with nothing moved (a file-tree
   hash before and after) and the same keychain names.
6. **Existing non-`stable` channel:** gets an empty store, leaves `shared/` byte-identical.
7. **Import:** copies only the chosen groups; never copies the cloud sign-in, WAN keys, pins, boards' consent or
   agent credentials; re-seals Vault entries (source and destination keys differ, the plain value never reaches
   disk); records `imported_from`; a second import adds missing rows and overwrites none; `--import-test-account`
   copies only `test-account` entries.
8a. **Work-store separation:** a channel on a non-production gateway, and a `task dev` build, open a work store that is not the
   host's: a task enqueued, a Presence claim or a scheduled job created in the host's work store is not visible to it, and the
   reverse; `stable` and a `local-*` build on the production gateway open the same file. Run on two homes in one test.
8. **Gateway bound to channel:** a channel that signed in to production and is started with `cloud:gateway=staging`
   comes up signed out, with the notice, using none of the stored cloud rows; flipping back restores it.
9. **No agent can answer the consent:** an agent token's `import` call without the person's confirmation is refused.
10. **Docs and settings checks** still pass; the removed flags are gone from the settings schema and the docs.

## 8. Later and optional

- Move `stable`'s data from `shared/` into `channels/stable/`. Cosmetic; needs the snapshot-and-verify migration
  this spec avoids. Do it only if the `shared/` name keeps confusing people.
- A window for the import (a card in a new channel's first run), and a profile switcher that launches a channel.
  Both are new surfaces; both wait for the freeze.
- Importing from a `stable` on another machine (a signed LAN transfer). The same command, a different source.

## 9. Before beta, and what is a new surface

**Before beta (safety fixes that remove or contain):**

1. The resolver and per-channel keychain names (section 2), with `stable` unchanged. This is the change that gives
   each channel its own state.
2. The gateway bound to the channel, and the banner (section 5.1).
3. The import as a command and MuxAPI action, because without it a new channel is unusable for anyone who wants
   their agents there. A command, no window.
4. Removing the isolated-auth flag, the shared-auth default and the adoption code, and the docs for all of it.

**Can wait:** section 8; the pruner (but track it, section 6); per-branch `local-*` naming if the decision is "no".

**A new surface:** only the import, and only as a command and MuxAPI action. The core change is not a feature: it
changes where existing data lives for new channels and removes mechanisms. If the freeze needs an explicit exception,
it is for the import command (item 3).

## 10. Decisions (taken as recommended)

1. **Headless service:** `stable`'s other half (shares `stable`'s folder, one writer at a time), or its own channel
   that starts empty and imports. Recommended: `stable`'s other half, so nothing changes for people who run it.
2. **`local-*` channels per build or per branch.** Recommended: per branch (rebuilds reuse their channel, import
   once).
3. **Test account's provider logins:** importable by tag with the test-account Vault entry, or a fresh sign-in in each
   test channel. Recommended: the Vault entry only; provider logins by their own sign-in or an API key.
4. **OAuth-rotating providers:** default to "sign in again" with an explicit copy option, as in 4.2. Recommended yes.
5. **The freeze exception for the import command** (section 9, item 3).

All five were approved as recommended on 2026-12-17: the headless service is `stable`'s other half; `local-*` channels are named per branch; the test account comes over by its Vault entry only and provider logins are signed in fresh; OAuth-rotating logins default to "sign in again" with an explicit copy option; the import command (a command and a MuxAPI action, no window) is covered by the freeze exception.

## 11. Slices

1. This spec, the resolver (`user_state_root`, `keychain_name`, the channels that own the legacy state) and its tests. No behaviour change.
2. Route the callers of the shared folder: host coordination versus user state, with a `state_dir` beside `shared_dir` in
   `DataPaths` and `resolve_state_root` / `resolve_host_root` in the registry; every manifest entry gets a scope and the
   machine-wide ones are checked against `HOST_COORDINATION`. Both roots are still the shared folder, so no behaviour change.
3. The flip: non-`stable` channels move to their own state folder and identity store, with the work-store carve-out.
4. Per-channel keychain account names.
5. The gateway bound to the channel, and the banner; look checks on macOS and Linux.
6. The import command (`agentmux channel import`) and the test builds' launch flag. The MuxAPI action and the connector
   connections' definitions follow in 6b.
7. Remove the isolated-auth flag, the shared-auth default and the adoption code; user docs for all of it.

Each slice reads its section 12 points first and corrects this spec in the same PR.

## 12. Not verified

Not read to the end: whether any other browser profile path is shared; the macOS harness keychain item; which
providers rotate refresh tokens; the people tables' physical store (their module header says the identity store).

Read in slice 3: the headless service runs on a channel named `headless` unless told otherwise, so it keeps the shared
folder as `stable` does. A migration that reads other channels' folders (the backfills from every sibling `objects.db`
and from the machine's shared folder) is recorded as applied without running in a channel that keeps state of its own,
since that channel starts empty.

Read in slice 5: every cloud-tied row is reached through the one sign-in read (`muxbus_load`), the per-agent credentials,
people and boards' cloud-read consent follow from being signed in, so the binding is one check in that read plus the
sign-in's begin and save: while the recorded gateway differs from the one in use, the stored sign-in is not read, none is
begun, and `muxbus.status` answers `login_state: "other_gateway"` with the reason (shown in the status bar and by
`agentmux status` and `agentmux account status`). The record is `cloud-gateway.json` in the channel's own state folder,
written the first time a sign-in is read or made (so an existing sign-in is bound by its next read), never written under the
environment override. Signing out in the channel clears the record, which is how it starts fresh on the gateway then named.

Read in slice 6: which providers rotate refresh tokens is not known from the code, so every provider the resolver
classifies as an OAuth login (a provider's own program keeping its sign-in in files) counts as one that can rotate: it is
listed to sign in again here, and copied only with `--copy-oauth`. A test pins the set. The rows an import reads live in
three files of the source channel: `store.db` (accounts, Global Memory), `identity-store.db` (links, the Vault, memory
bundles) and the newest `objects.db` (agent definitions); each table is copied into the same-named file of the destination.
A source that keeps its secrets in sealed files of its own cannot have them read by another channel's key: those accounts are
named as not copied, not skipped silently. The command refuses while the destination channel's server runs, because the
server holds what it loaded; a launch with `--import-test-account` copies at start, before anything is loaded.

Read in slice 7: the flag changed one thing, where a provider's credential folders live, and the flip (slice 3) already put them in the channel's own state folder, so the flag's `=1` branch was a second, narrower isolation that no channel used by default. Its call sites (the credential folder root, the shared-store path, the Global Memory scope, the sibling scan of the shared-store backfill, the MuxBus per-row scope and the history link of an isolated credential folder) all follow the channel's state folder now. `AGENTMUX_ISOLATED_SETTINGS` is a separate switch with its own override and is left for the settings follow-up, as is the test lock still named after the flag.

The build slice that touches each point not yet read starts by reading it.
