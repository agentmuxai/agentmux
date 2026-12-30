# Spec: the Toolchain keeps models and provider tools current without a new release

**Status:** active — step 1 is PR #11839: the signed files, the cache and the one baseline, with no key listed and
nothing published. The later steps are not built. Written 2026-12-21; section 3.7 (seven cases that decide whether
moving a CLI version is safe) added, section 2 corrected and section 5 reordered 2026-12-25.

## 1. What this is for

A provider ships a new model or a new version of its command-line tool, and today the person waits for the next AgentMux
release to get it. This spec makes both updatable between releases, and puts the choice in the Toolchain pane: the person
(or an agent, through MuxAPI) can see what is installed and available per provider, install or remove models, and move a
provider's CLI to another version or back.

Non-goals: new providers (a provider is code and stays release-only), local model servers, and anything that changes how
AgentMux reads a CLI's output.

## 2. What is true today

- A provider's CLI version is a compile-time pin, written twice: `pinned_version` in each provider definition
  (`crates/srv-core/src/backend/providers/*.rs`) and `pinnedVersion` in `frontend/app/view/agent/providers/catalog.ts`.
  `catalog-parity.test.ts` fails the build when they differ.
- A CLI installs into `<shared>/cli/<provider>/<pinned_version>/` (`cli_install.rs`), a folder per version behind an install
  lock, so two versions can sit side by side. A provider with companion packages has them in the folder name too.
- `cli_prune.rs` removes by disuse, never by version number: a folder goes only when it is not this build's pin, no
  running process mentions it and nothing has used it for 30 days, and only when asked. On Windows the process scan is not
  made, so nothing is removed there. Other AgentMux builds on the machine share these folders.
- Three providers that are not on npm are installed by AgentMux from a pinned file or a `uv` tool, each asset with a hash
  (`cli_download.rs`, `cli_uv.rs`). Agy is installed by the person and found on their machine.
- Which copy an agent runs: the person's own (`system` source, a custom command, or `cli:usepath`), else the shared
  install. When the current pin cannot be installed, the agent starts on the old copy and its pane says so. That is the
  only fall-back to another version.
- The Toolchain pane's update step installs the pinned version (`ProviderUpdateInline.tsx`). Nothing there chooses a
  version, and no setting pins one.
- A container agent installs the pinned version into its own folder at first start (`container/cli.rs`).
- Model lists are bundled in the frontend catalog. Codex's list, and those of the ACP harnesses, are also read at runtime
  (`providers.models`); Claude's is the bundled one. Route models (`model_gateway/catalog.rs`) are compiled in with prices
  that the spend cap counts with.
- Two signed-fetch patterns exist: the release manifest (envelope plus detached Ed25519 signature, one key pinned in the
  build, `update_manifest.rs`), and the skills catalog (a signed index, a list of trusted keys so a rotation can overlap,
  `skill_catalog.rs`).

## 3. Design

### 3.1 One manifest, one source of truth

A **toolchain manifest**, format 1, is a small JSON file published at a fixed address. Beside it are an envelope naming it
by hash (and saying what kind of file it is) and detached Ed25519 signatures of the envelope, checked against **lists** of
public keys in the build so a rotation overlaps. It carries:

- `sequence` (a number that only goes up), `issued_at` and `valid_until`. A build refuses a lower sequence than it has seen,
  so a replayed old file cannot roll anyone back. It refuses a file valid for more than 90 days, or issued more than 48
  hours ahead of the computer's clock. After `valid_until`, nothing new is offered or installed from it; what it withdrew
  stays withdrawn and what is installed stays as it is.
- per provider, **CLI versions**: `version`, `status` (`current`, `offered`, `withdrawn`), `requires_agentmux` (the lowest
  build that understands this version's output), the install source with a hash for **everything that gets executed** (for
  npm, a lockfile naming every package, per-platform ones and dependencies included, with its integrity; else per-platform
  asset with SHA-256), which install scripts it needs, and the platforms it passed the checks on.
- per provider, **models**: id, label, context, capabilities, `status` (`current`, `deprecated`, `removed`), `replaced_by`,
  `supersedes` (the older ids a new model is the successor of) and `support_ends` (a date, once announced).

The build also ships a **baseline** of the same shape, generated at build time. The baseline replaces the two hand-kept
copies of each pin: Rust and TypeScript are both generated from it, and the pin comparisons between them retire. A device that
never reaches the network behaves exactly as today.

**Fetch:** at startup, daily after, and when the Toolchain pane opens. It follows the person's existing setting for update
checks: with `update:auto` off (or `AGENTMUX_NO_AUTO_UPDATE`) nothing is fetched by itself, only when the person presses
**Check now**. The request carries nothing about the person. The last good manifest is kept on disk; a failed or unsigned
fetch changes nothing.

**Keys:** a build trusts three kinds, each for one kind of file:

- a **signing key** signs manifests;
- a **status key** signs a small status file, which can only keep a manifest the build already holds offerable for longer
  and withdraw versions. It cannot add a version, a package, an address or a script. If everything is withdrawn, the build
  uses its baseline;
- a **recovery key** signs revocations only, naming keys that are no longer trusted. A build keeps a revocation for good,
  and forgets what the revoked key said: its files, its withdrawals and the sequence numbers it used.

A refused file leaves the last good one in force and never stops an agent from starting. Until the real keys exist the
lists are empty and nothing is fetched. A release build never holds a test key, and a test fails if it would.

**What the manifest may not do:** it cannot name a package other than the provider definition's own `npm_package` (and the
dependencies its lockfile pins), change an install command, point at a host outside the provider's allowed download hosts,
or add a provider. It chooses versions and models, nothing else.

**Nothing of a new version runs before its hash is checked: fetch, check, then install.** An install from the manifest
never uses `npm install <pkg>@<version>`, which resolves dependencies itself and runs their scripts. It uses `npm ci`
against the manifest's lockfile with `--ignore-scripts`: each tarball is checked against its recorded integrity as it is
unpacked, and no script runs. Only when that has succeeded for every package are the listed scripts run (`npm rebuild`
of those packages), or AgentMux does their work itself, as it already does when Claude Code's postinstall is skipped
(`claude_native_bin.rs`). A script that downloads code cannot be checked this way: such a file is listed with its own hash
and fetched and checked by AgentMux, or the version is not offered. Python environments install from the hash-locked file
with prebuilt wheels only, so no package build runs. Container installs follow the same rules inside the container.
A manifest cannot bring in code its publisher did not release. Before anything is fetched, every lockfile entry must be
declared by its parent's manifest on the npm registry, resolve to the registry and carry the registry's own integrity. A
download's address must sit under a path the build lists for that provider, not only on an allowed host. Which packages may
run a script is listed in the build.

Tests: a changed tarball, a package missing from the lockfile, a package no parent declares and a script not on the list
each leave nothing run.

### 3.2 What becomes updatable, and what stays release-only

| Updatable between releases | Release-only |
| --- | --- |
| Which CLI versions exist, are offered, or are withdrawn | The code that reads a CLI's output and drives it |
| The model list per subscription provider (ids, labels, windows, capabilities, deprecations, replacements) | A new provider or harness |
| The default CLI version per provider | The launcher, the updater, the signing keys' first install |
| | Route models' prices and the spend cap (a price that is lower than the real one lets spend run past the cap; the manifest may add route models only in a later step, and never lower a price) |
| | The container base image |

A manifest entry whose `requires_agentmux` is above the running build is listed in the pane as "needs a newer AgentMux"
and never offered.

### 3.3 Which version a CLI runs

Effective version, first match wins: the agent's own pin, the person's choice for the provider, the manifest's `current`,
the baseline. The agent pin is a new field on the agent definition (`cli_version`), set in the pane or through MuxAPI.

- **Nothing changes under a running agent.** A new effective version applies at the agent's next start. The pane says "will
  use 2.1.400 at its next start".
- **Rollback** is the person choosing the previous version, or AgentMux going back by itself (3.7.1). It needs no download:
  to the disuse rule of section 2, pruning adds two folders it keeps, the last version that worked here (3.7.1) and any
  version an agent pins.
- **Withdrawn:** a running agent carries on, and its pane and the Toolchain row say the version was withdrawn and offer
  **Restart when idle** (3.7.6). At its next start it moves to the effective version in any case, with one line saying why.
  A withdrawn version is never offered again.
- **Auto-update** per provider, off by default for CLIs: the pane shows "2.1.400 is available and checked" with one
  button. Models appear without a button (3.4).

### 3.4 Models

A model needs no download, so "install" means *selectable* and "remove" means *hidden and not a default*. The Toolchain
pane lists the manifest's models per provider with a switch each, plus **Add a model by id** for one the manifest does not
list yet (marked "not in the catalog", unchecked by AgentMux, sent to the provider as typed). New `current` models are on
by default, `deprecated` ones stay on with a note, `removed` ones are off.

One installed list (`toolchain.models`, per provider) feeds the new-agent picker, the model dropdown and MuxAPI, replacing
the bundled catalog read in those places. The provider's own refresh (Claude, Codex) stays and merges into the same list.

### 3.4a Which model an agent uses, new models, and upgrading

An agent keeps the model it was set up with for as long as its harness still supports it. A person who has used an older
model on purpose is never moved. New agents start on the provider's current model.

- **An agent's model is recorded, never "whatever is the default".** Today an agent with no model set follows the
  provider's default, so a manifest that moves the default would move such agents silently. When an agent is created, the
  model it gets is written into its definition; agents that already exist with none are given their present effective model
  once, the first time a build with this feature starts. After that, only a person (or an agent acting for them through
  MuxAPI, recorded as that agent) changes it.
- **Telling the person, once.** The first time this device learns of a `current` model it has not announced (from the
  manifest or the provider's own refresh), the person gets one notice in the app ("Claude has a new model: X") that opens the
  Toolchain row, and the provider's row carries a badge until the person has opened it or dismissed it. Announced model ids are
  remembered per device, so a restart or a second window does not repeat it. A provider that ships three models in a day
  gets one notice naming them, not three.
- **Upgrading is a choice.** The notice and the row offer **Upgrade**, which opens a short list of the agents of that provider
  whose model the new one supersedes (the manifest's `supersedes` field names which). The person ticks agents one by one,
  or presses **Upgrade all**, then confirms. Nothing is ticked beforehand and nothing happens without the confirm. The
  new model applies at each agent's next start; a running session is not changed under it. The same action is a MuxAPI
  `upgrade_models` call, with the same confirm rule for an agent acting on others' agents: it can change only its own model
  unless the person has allowed more.
- **When support ends.** A model has `support_ends` in the manifest once the provider or the harness announces it. From the
  moment it is listed, and again 7 days before the date, the person gets a notice and the badge, and each agent on that
  model shows one line in its pane ("X stops working on <date>; upgrade"). When the date passes, or when the provider's own
  refresh stops listing the model, an agent on it moves at its next start to `replaced_by`, else the provider's default,
  with one line in its pane saying so and a log line. A running session is never cut off by this spec. A model the provider
  drops with no warning cannot be warned about ahead; the fall-back and the pane line still apply.
- **Removing a model by hand** (3.4's switch) follows the same rule: running sessions keep going, and an agent still on it
  moves at its next start.

### 3.5 Safety of a CLI update

A CLI update runs new code, so it is a risky path. A version reaches `offered` or `current` only after every check below
has passed on each platform the version is listed for, on test machines. A failing platform leaves the version out of that
platform's list. A check a provider has no feature for is recorded as not applicable; none is skipped silently.

| Check | What exists today |
| --- | --- |
| Install, integrity, `--version` answers, sign-in | Stub launch check and sign-in watch |
| One turn, and a tool call | Codex: recorded fixtures. Claude: a hook contract run against a stand-in API, shell calls only |
| Resume on the same version | Codex fixtures only |
| Resume across versions, both ways (3.7.2) | None |
| A message sent in the middle of a turn | None |
| Stop in the middle of a turn, and a new turn after it | None |
| Compaction, asked for and automatic | None |
| Old and new version on one config folder (3.7.3) | None |
| Every flag AgentMux passes is accepted; the output parses with no unknown event type | Codex: fixtures and app-server schema gate |

The recorded fixtures check files, not a running CLI. The missing checks are built with the CLI-version step (section 5),
because without them no version can be offered. Their results go into the manifest, per version and platform.

### 3.6 MuxAPI and agents

A `Toolchain` tool with actions `list`, `models`, `install_model`, `remove_model`, `versions`, `install`, `pin`
(an agent's or the provider's version), `rollback`. Every change is recorded as the agent that made it, in the same history
the Vault uses. The person can turn an agent's Toolchain changes off per agent (the refusal says where to turn it back
on); reads are always allowed. The default is allowed, because nothing here is a secret and every change is undoable.

**Container agents** use the same tool; srv does the work on their behalf, so they never run an installer on the host. A
container's CLI comes from its own folder at start (today's behaviour), so a container agent's effective version needs no
image rebuild: the image holds only the base tools, which stay release-only.

### 3.7 The cases that decide whether moving a version is safe

Cases 3.7.1 to 3.7.4 (3.7.4 is the table in 3.5) are built before anyone can install a new CLI version this way.

#### 3.7.1 A new version that does not work on this computer

Today a CLI that cannot be launched is reported to the person, and a failed turn is classified; neither tries another
version.

- The device records, per provider **and per place it runs** (the computer itself, its containers, a WSL distribution),
  the **last working version**: one that has completed a turn there. The build's baseline stands until there is one. The
  marks "on trial" and "failed" are kept the same way: a container on a Windows computer runs the Linux build, so one says
  nothing about the other. "Here" and "this computer" below mean that place.
- A version that has not yet completed a turn here is **on trial**. It goes back by itself when it does not install or does
  not answer `--version` (it then never becomes effective), when its process cannot start or exits before its first answer,
  or when its first turn fails for a reason that is not one of these: sign-in, quota, network or provider offline, a model
  the account cannot use, a stop by a person or an agent. Those say nothing about the version.
- Going back means: the version is marked "failed on this computer", agents that were to use it use the last working one at
  their next start, the failed agent is restarted on it, and its pane and the Toolchain row say what happened and why, with
  **Try again**. The automatic move is recorded as AgentMux's own.
- Going back never lands on a withdrawn version, on one the build cannot drive, or on one that failed here. When no
  earlier working version qualifies, it goes to the baseline. When the failed version is the baseline, or the baseline
  does not qualify either, it stops and says so: the agent is not restarted.
- The message that was being handled is sent again only if the failed turn produced no output and ran no tool. Otherwise
  the pane says it was not finished, and the person or the sender decides.
- A turn that gives no answer and does not fail (the existing "No answer yet" row) does not go back by itself; the row
  offers it.
- Once a version has completed a turn here, later failures are ordinary failures.

Tests: each trigger goes back once and says so; each excluded reason does not; a turn that ran a tool is not sent again; a
version that failed is not tried again until asked.

#### 3.7.2 Resuming a conversation across versions

Today a resume that fails drops the saved session id and starts a new conversation (with a banner for Claude), which is
right for a session that is gone and wrong for one that only this version cannot read.

- AgentMux records, with each agent's saved session id, the CLI version that last wrote the session.
- A resume that fails on a **different** version than that one keeps the id and the files. The agent starts a new
  conversation and the pane says: "<version> can't open the conversation made on <newer version>. It is kept: going back to
  <newer version> opens it again." Going forward resumes it.
- Before a version resumes a session another version wrote, Claude's and Codex's session file is copied aside, so the older
  version can open the conversation as it was if the newer one rewrites the file. For providers whose session files
  AgentMux cannot locate, no copy is made and the row says so.
- These copies are people's conversations. There is one per session and move; a copy goes after 30 days, and at once when
  its conversation or its agent is deleted. The disk-space row counts them. They are never exported or synced.
- Check 3.5 tests both directions per provider. The manifest records, per version, the oldest version whose sessions it
  opens and the oldest version that opens its sessions. Before a move, the pane says how many agents' conversations will
  not open afterwards. Where it could not be tested, it says "unknown".

Tests: an unreadable resume after a move keeps the id; going forward again resumes it; the warning counts the right agents.

#### 3.7.3 Different versions sharing one login and config folder

Agents bound to one account share its config folder, and Claude and Codex refresh their own sign-in there. A refresh token
is spent when used. For Claude, AgentMux lets one start at a time refresh an expired token per folder; Codex, and a refresh
in a long-running process, have no such guard. AgentMux also writes some harnesses' settings into these folders.

- Mixed versions on one folder are the normal case (pins, and moves that apply at the next start), so check 3.5 runs them:
  each version refreshes and the other still works afterwards, and the older one starts on a folder the newer one has
  written settings into.
- A version that fails this against a version in use is not mixed with it: choosing it moves every agent of that account at
  its next start, and the confirm names them. A pin that would mix them is refused with that reason.
- The one-start-at-a-time guard stays keyed by folder, whatever the version.
- Before a version first runs on a folder, its settings files are copied aside; they are put back only if an older version
  cannot start on the newer ones, and the pane says so. Sign-in files are never copied or put back: a restored refresh
  token is a spent one.

Tests: the confirm lists the account's agents; settings are restored only for the start failure; no sign-in file is ever
copied.

#### 3.7.4 Checks before a version is offered

The table in 3.5.

#### 3.7.5 A version the person chose, against a newer AgentMux

Today no version choice is stored. With one, an old choice must not hold agents on a CLI the build no longer drives.

- The build's baseline names, per provider, the **oldest version it can drive**. A choice or a pin below it, or a
  withdrawn one, is dropped: the agent uses the effective version at its next start and the person is told once.
- A stored choice remembers whether it was newer or older than the current version when it was made. A choice that was
  **newer** (taking an update early) lapses once the current version reaches it. A choice that was **older** (holding back)
  stays while it is supported, and the row says "held on X; current is Y" with a button to follow the current version.
- An agent's pin is deliberate either way: it stays while supported.
- Choices apply to AgentMux's own install only. With the person's own copy (`system`, `cli:usepath`, a custom command) the
  pane says their copy is used and offers no version rows.
- A version above what a build can read is never offered by it (`requires_agentmux`), so two builds on one computer can
  show different lists.

Tests: an upgrade of AgentMux drops an unsupported choice and keeps a supported hold; an early update lapses.

#### 3.7.6 Agents that run for days

Today AgentMux does not record which version a process started with. It can restart an agent when its turn ends (model
switches use this).

- Each start records its CLI version in the agent's runtime status.
- The Toolchain row lists the agents still on another version than the effective one, with **Restart when idle** for one or
  all, using the existing restart path. It never interrupts a turn, can be cancelled until it happens, and resumes the
  conversation (3.7.2).
- An agent that starts a process for each turn moves at its next turn by itself.
- A folder a running process uses is not pruned; where processes cannot be listed (Windows), nothing is pruned, as today.

Tests: the list matches what is running; a restart waits for the turn; a cancelled one does not happen.

#### 3.7.7 An agent moved to a computer without its chosen version

Today an exported agent carries no CLI version, and the other computer installs its own pin at the agent's first start.

- The export carries the agent's own pin, never the sending computer's provider-wide choice. A build that does not know the
  field imports the agent without it.
- At its first start, a pin that the receiving computer can install (listed, not withdrawn, supported by its build, checked
  for its platform) is installed, with the usual "installing" line.
- One it cannot install (offline, withdrawn, unsupported, another platform) does not stop the agent: it starts on the
  effective version, keeps the pin, and its pane says which version it asked for, which it got and why. The pin applies at
  the first start where it can.
- A container agent follows the same rules in its own folder.

Tests: each reason gives the line and a running agent; the pin applies later.

## 4. Open questions, with a recommendation each

1. **Offer or apply new CLI versions automatically?** Offer, with one click; auto-apply is a per-provider setting, off.
2. **Who signs and publishes?** The manifest has its own key, and a person approves each change. Signing and publishing
   are outside this spec.
3. **Include route models' prices?** No, not in the first build (see 3.2).
4. **Before the beta?** Settled: all steps are built, in the order of section 5.
5. **A beta channel for versions?** Not yet; one `current` per provider keeps the pane readable.
6. **Who is moved by a new model?** Nobody, unless the person confirms; recommended pre-selection: none. The notice appears
   once per model per device and the badge stays until the row is opened or the notice dismissed.
7. **When does an upgrade take effect?** At the agent's next start (recommended), so a session in progress keeps the
   model it began with; a "restart now" button on the confirm is a follow-up.
8. **How far ahead is the end of support announced?** On listing and 7 days before (recommended); the fall-back is
   the manifest's `replaced_by`, else the provider's default.
9. **How long to keep old CLI versions?** By disuse as today, plus the last working one and any an agent pins (3.3); the
   pane shows the disk they use (the existing disk-space row).

## 5. Build order (one PR each)

Order: 1, then 3, then 2 and 2b, then 4 and 5. Publishing (6) is separate. The steps keep their numbers.

1. **Manifest and baseline.** Format, verify, fetch, last-good cache, trusted key list, the generated baseline replacing
   both pin copies and retiring the parity test. Tests: a signed fixture verifies; a bad signature, a lower sequence and an
   unknown field are each refused; an expired file offers nothing new; a build with no network equals today; with an empty key list nothing
   is fetched, and no test key is in a release build; with `update:auto` off nothing is fetched by itself.
2. **Models.** `toolchain.models`, the pickers and dropdown read it, the pane's model switches and Add by id, the
   removed and deprecated behaviour at next start, the recorded model per agent (3.4a), the new-model notice and
   badge, and the support-end warning and fall-back. Tests: a manifest model appears without a restart; a removed model
   leaves a running session alone; an agent created with no explicit model has one recorded and a moved default does not
   move it; one new model gives one notice and no repeat after a restart; a support end warns on listing and 7 days
   ahead and moves the agent only at its next start.
2b. **Upgrade.** The Upgrade list and confirm in the Toolchain row and the notice, and `upgrade_models` in MuxAPI. Tests:
   nothing is ticked beforehand; Upgrade all changes only the confirmed agents; the new model applies at the next start;
   an agent cannot upgrade another's model without the person's allowance.
3. **CLI versions.** The effective-version order, what pruning keeps (3.3), the pane's version rows, install and rollback,
   withdrawal, hashes checked before anything runs (3.1), and cases 3.7.1 to 3.7.6 with the missing checks of 3.5.
   Tests: rollback needs no download; a version above the build is not offered; those of 3.7. In four parts, each its own
   PR; installing a chosen version stays off until a, b and c are in:
   - **a.** The missing checks of 3.5.
   - **b.** The effective version, install, and going back (3.7.1, 3.7.5).
   - **c.** Sessions and the shared config folder (3.7.2, 3.7.3).
   - **d.** The pane's version rows and 3.7.6, with before-and-after pictures approved before it merges.
4. **Per-agent pin** in the agent definition, used by agent open and by the container's first-start install, carried by
   export (3.7.7).
5. **MuxAPI `Toolchain` tool** and the per-agent switch, with the tool-list snapshot.
6. **Publishing**, tracked outside this repository.

Public-repo note: the publishing side's details, keys and the checks' hosts are not described here.
