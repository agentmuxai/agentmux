# Spec: Omarchy's own agents work inside AgentMux

**Status:** active, approved on 2026-12-09 with the five recommendations (D1 to D5) as written. Task #49684 (spec; the build is #49685). Tansy, 2026-12-09, written against `origin/main` at `bcba39d8` and Omarchy's `main` at `e828d50` (2026-12-09). Nothing here is built by this document.

**The ask, in one line:** a person on Omarchy opens AgentMux and the agents Omarchy already gave them are there, signed in as they already are, with their default one a single keypress away, and the models they already run on the machine are usable. Omarchy support is required for the beta; this is the priority inside it.

**Section 7 lists the five decisions** (all approved as recommended). Everything else is the plan the build follows.

---

## 1. What Omarchy is, as far as agents go (verified against its repository)

Omarchy 4 treats coding agents as part of the system. Facts that matter to AgentMux, each from the repository at the commit above:

- **One list of 23 agent ids** (`bin/omarchy-default-agent`): `pi, omp (Oh My Pi), opencode, ori, claude, codex, crush, grok, openclaw, agy (Antigravity; also answers to "gemini"), hermes, copilot, muse, cursor-agent, kimi, qwen, dsh (DeepSeek Harness), mcode (MiniMax Code), freebuff, kilo, devin, amp`, and `local` (a local model, which opens in Pi). The brief's list of 13 is Omarchy 4.0.4's; it has grown.
- **The default agent** is one word in `~/.config/omarchy/defaults/agent`. Omarchy ships with none chosen. `omarchy default agent <name>` sets it, installing the agent first. `omarchy agent` launches it, with each agent's own "do not stop to ask" flag.
- **Installs are packages** from Omarchy's own repository, on a fast ring that `omarchy update` keeps current (`bin/omarchy-install-ai-cli`: `claude` is `claude-code`, `codex` is `openai-codex`, and so on). Only Pi is in the base install. Two agents are exceptions: **Hermes and OpenClaw are self-updating runtimes in the person's home**, not packages. An agent counts as installed when its command is on `PATH`; a person's own copy (for example Cursor's link in `~/.local/bin`) counts.
- **Accounts.** Omarchy lets a person hold several subscription accounts for `claude`, `codex` and `grok`. It writes a small dispatcher script per CLI in `~/.local/state/omarchy/agent-accounts/bin/` that runs the real CLI as the selected account (it sets `CLAUDE_CONFIG_DIR` or `CODEX_HOME`), and puts that folder first on `PATH`. Its tools skip the dispatcher when they look for "the real CLI".
- **Sign-in state** is written by per-agent collectors to `~/.local/state/omarchy/agents/usage/<agent>.json` (`ready`, `tierLabel`, limits). Collectors only read an agent's credentials; they never rewrite them.
- **Shared instructions and skills.** `~/.agents/AGENTS.md` is linked into every harness; Omarchy's own skills (`omarchy`, `omarchy-make-theme`, `-make-app`, `-make-plugin`, `-make-game`, `-contribute`, `-diagnose-crash`) are linked into `~/.agents/skills` and each harness's skill folder. The `omarchy` skill is what lets an agent reconfigure the desktop (Hyprland, themes, the bar), and it tells the agent to use `sudo` or `pkexec` for privileged steps.
- **Local models.** `omarchy models` (package `omarchy-local-ai`) runs open models in Podman containers on loopback ports beginning at 11435, each behind a private key file under `~/.config/omarchy/agent-local/`. It writes `~/.local/state/omarchy/agent-local/status.json` (which models are set up, `unit` state, `endpoint` with `/v1`) and `list.json`, and `omarchy-models overlay pi|opencode [recipe]` prints three lines (overlay path, provider id, model id) that launch Pi or OpenCode against a running model. A model can be shared over Tailscale and a paired machine's models appear in `network.json`. Ollama and LM Studio are separate installs from the Omarchy menu; Omarchy has a usage collector for Ollama Cloud.
- **The version.** `/usr/share/omarchy/version` is stale; the real version is the `omarchy` (or `omarchy-dev`) pacman package.

## 2. What AgentMux already does (verified; do not rebuild)

Built and on main, with the files that hold it:

| Piece | State | Where |
|---|---|---|
| Detect Omarchy (folder `/usr/share/omarchy` on Linux) | done | `backend/omarchy.rs` |
| Read the default agent and each agent's `ready` and `tierLabel`; read nothing else from an agent's own files | done | `omarchy.rs` |
| `omarchy.detect` RPC: present, and for each Omarchy agent that AgentMux can run its id, harness, default flag, signed-in flag, tier, and whether AgentMux's own command is on `PATH` | done | `omarchy_handlers.rs` |
| Eight Omarchy ids mapped to AgentMux harnesses: `claude codex grok copilot pi opencode dsh muse` | done | `OMARCHY_AGENTS` |
| A picker group "On this computer (Omarchy)" above New Agent, default starred and first, "Signed in", tier and "Sign-in needed" chips | done | `agent-picker-omarchy.ts`, `agent-picker-parts.tsx` |
| **System CLI source:** an agent created from an Omarchy card runs the CLI on `PATH` and never installs a copy; a missing one is a clear error; a moved agent keeps the choice only if Omarchy is present there | done | `agent_cli_source.rs`, `cli_handlers.rs`, `agent_archive/` |
| A version-changed notice in the pane when a CLI's version differs from the last run | done | `cli_notice.rs` |
| `~/.agents/AGENTS.md` and `~/.agents/skills/*` (so the Omarchy skills) added to host agents, read-only, an agent's own skill of the same name winning | done | `omarchy.rs`, `agent_skill_files.rs` |
| The look: 24 Omarchy palettes, hard corners, the Omarchy skin | done | the themes spec; **not this spec's** |
| A signed pacman repository for AgentMux itself | draft | the pacman spec; **not this spec's** |
| A Claude Code agent pointed at Ollama, LM Studio or a LAN server through environment variables | done | `agent_env.rs`, `SPEC_AGENT_MODEL_ENDPOINT_ENV_2026_11_08.md` |

**What is missing**, which is this spec: (a) the person's existing sign-in is not used on purpose (the code says "a separate, later step"); (b) no Omarchy version; (c) the default agent is starred, not selected; (d) a system copy is never checked, only noticed; (e) Omarchy's model list and local models are not read; (f) fifteen of Omarchy's agents have no card; (g) containers get none of it (correct, section 9).

## 3. Detection and the version (item 1)

Keep detection as it is (folder present, Linux). Add:

1. **The version, by reading a file, not running a program.** The pacman database keeps `/var/lib/pacman/local/omarchy-<version>/` (or `omarchy-dev-<version>/` on the edge channel). Read the folder name; no command is run. A missing or odd name is "unknown", never an error.
2. **Show it** in the picker group's subtitle ("Omarchy 4.x") and in the diagnostics text a person copies into a bug report. Log it once at startup.
3. **No minimum-version gate.** AgentMux feature-detects: each file it reads either exists with the shape it expects or it is treated as absent. Omarchy changes fast (its own `version` file has not moved from `4.0.0.alpha`), and a version gate would fail on a renamed package. The weekly upstream check that already exists for the themes (`omarchy-watch.yml`) is extended to also fail on a change to the five paths this spec reads, so a breaking change is seen within a week.
4. **The list of agents** becomes one table in Rust and one in the frontend, generated from a single data file (`schema/omarchy-agents.json`: Omarchy id, name, AgentMux harness or none, install kind, probe state). Today the Rust list and the picker both hard-code ids; the data file removes the third copy that adding fifteen agents would create.

## 4. Use Omarchy's installs, and what a different version means (item 2)

The system-CLI source stays the way an Omarchy card runs an agent. Changes:

1. **Resolve through the account dispatcher** for `claude`, `codex` and `grok`: when `~/.local/state/omarchy/agent-accounts/bin/<cli>` exists, that is the command AgentMux starts, so the account the person selected in Omarchy's agents panel is the account that runs. If it does not exist, the CLI on `PATH`. (Build step 1 verifies that an agent AgentMux starts sees `PATH` the way a login shell does; if it does not, AgentMux names the dispatcher path directly.)
2. **A capability check, not a version pin.** The first start of a system copy runs the harness's normal handshake (`initialize` for the protocol harnesses). If it succeeds, the copy is used whatever its version, and the existing version-changed notice reports a difference. If it fails, the card says "This version of <agent> is newer or older than AgentMux understands" and offers **"Use AgentMux's copy instead"**, which switches that agent to the managed source (the existing fallback path moved agents already use). It never refuses silently and never edits the person's install.
3. **Hermes and OpenClaw** are runtimes in the person's home and may not be on `PATH`. For Hermes the system source looks at `PATH` first, then the home runtime that Omarchy's Hermes installer (`omarchy-install-hermes-cli`) sets up, whose location the build reads from that script and pins in the table. OpenClaw is not in beta (section 6).
4. **AgentMux never installs or updates an Omarchy agent.** `omarchy update` owns them. If the CLI is missing the card says "Install it from Omarchy: `omarchy install ai cli <agent>`" with that line as a copy button; AgentMux does not run it: installing is the person's step, and whether a password is asked is Omarchy's rule.

## 5. Signing in: use the sign-in the person already has (the missing piece)

**Today** an Omarchy card runs the right CLI, and the "Signed in" chip comes from Omarchy's usage record, but nothing says which login the agent uses.

**Proposal (recommended):**

1. A system-source agent of `claude`, `codex` or `grok` **sets no `CLAUDE_CONFIG_DIR` or `CODEX_HOME` of its own**, so the CLI uses the login the dispatcher or the person's home already holds. AgentMux does not read, copy or move a credential, as today (the module's non-goal stands).
2. **Switching accounts stays Omarchy's.** AgentMux's own account feature (per-agent bound accounts) is for managed agents. On an Omarchy card the account line reads "Account: set in Omarchy's agents panel" with a button that opens it (`omarchy-shell omarchy.agents open`, run only if the command exists).
3. **"Sign-in needed"** (the chip exists) opens a terminal pane running the CLI's own login, as AgentMux's existing CLI-login flow does for managed agents, with no capture of what is typed. After it, AgentMux re-reads the usage record (a file read) and the chip changes.
4. **Agents with no usage collector** show no chip; they start and, if the CLI asks to sign in, the pane shows it.
5. **Do not auto-start.** Nothing starts an agent without the person choosing one (section 6 item 2).

**Decision D1 (operator):** is "the Omarchy card uses Omarchy's sign-in and Omarchy's account switcher" right, or should an Omarchy card also offer AgentMux's own account binding? Recommendation: Omarchy's only on an Omarchy card; the person who wants AgentMux's accounts uses the ordinary New Agent cards below it.

## 6. The picker: every Omarchy agent mapped (item 3)

### 6.1 Behaviour changes (beta)

1. **Preselect the default.** On Omarchy, the New Agent picker opens with the person's default agent's card focused, so Enter starts it. If none is chosen (Omarchy ships with none), the group shows "Choose a default in Omarchy: `omarchy default agent <name>`" and nothing is focused. This is the "preselected" of the brief; today it is only starred and sorted first.
2. **First run.** On Omarchy with an empty workspace, the empty state offers one primary button, "Start <default agent>", above the ordinary cards. It starts nothing by itself.
3. **A gap agent that the person has installed** (for example Crush) could appear as a card that opens the CLI in an AgentMux terminal pane, with no AgentMux features beyond the pane. A card that runs `omarchy agent --agent <id>` is rejected: that opens a window outside AgentMux. **Decision D2** below says whether to ship the terminal card.

### 6.2 The table

"Harness" means AgentMux's compiled harness. "Manifest" means the bring-your-own-harness route (`SPEC_BYO_HARNESS_CUSTOM_ACP_MANIFEST_2026_11_12.md`, steps A and B built), which adds an ACP-speaking agent by data, with no Rust and no release. Whether each gap agent speaks ACP is **not verified**: the first build step runs `<cli> --help` and the ACP subcommand on the Omarchy test machine and fills the last column, and nothing in the "beta" column ships before it does.

| Omarchy id | Name | Install kind | AgentMux today | Cost to add | Recommendation |
|---|---|---|---|---|---|
| `claude` | Claude Code | package | harness, card built | none | beta (built) |
| `codex` | Codex | package | harness, card built | none | beta (built) |
| `grok` | Grok | package | harness, card built | none | beta (built) |
| `copilot` | GitHub Copilot | package | harness, card built | none | beta (built) |
| `pi` | Pi | base | harness, card built | none | beta (built) |
| `opencode` | OpenCode | package | harness, card built | none | beta (built) |
| `dsh` | DeepSeek Harness | package | harness, card built | none | beta (built) |
| `muse` | Muse Code | package | harness, card built | none | beta (built) |
| `hermes` | Hermes | home runtime | harness in build (#49676) | card and system source only, after that merges | **beta**, when #49676 lands |
| `agy` | Antigravity | package | none; an old id retired from AgentMux; **not** the Gemini CLI that AgentMux has | manifest if it speaks ACP, else a harness (days) | beta only if it speaks ACP; else after |
| `omp` | Oh My Pi | package | none; a Pi variant (shares Pi's session format) | likely a Pi-harness variant: small | after beta unless the probe shows it is one flag |
| `kilo` | Kilo | package | none; OpenCode-based flags | manifest, if its ACP command matches OpenCode's | after beta (cheap) |
| `qwen` | Qwen Code | package | none | manifest if ACP | after beta (cheap) |
| `kimi` | Kimi | package | none | manifest if ACP | after beta (cheap) |
| `cursor-agent` | Cursor CLI | package | none | manifest if ACP | after beta (cheap) |
| `openclaw` | OpenClaw | home runtime plus a gateway | none | its launcher manages a gateway; a harness | after beta |
| `crush` | Crush | package | none; retired | harness or terminal-only | after beta |
| `amp` | Amp | package | none | harness | after beta |
| `devin` | Devin CLI | package | none | harness | after beta |
| `mcode` | MiniMax Code | package | none | harness | after beta |
| `ori` | Ori (OpenRouter) | package | none | harness | after beta |
| `freebuff` | Freebuff | package | none (takes no starting prompt) | harness | after beta, low value |
| `local` | A local model | a Pi session on a model | Pi harness exists | section 8 | beta, through Pi |

**Beta is the eight built plus Hermes, plus `local` through Pi:** nine harnesses of Omarchy's 23, which are the mainstream ones. Antigravity is the one mainstream gap: if the probe shows ACP, a manifest makes it beta at small cost; if not, it waits.

**Decision D2 (operator):** (a) is Antigravity in beta; (b) do the cheap manifest agents (Kilo, Qwen, Kimi, Cursor) ride the beta if the probe shows ACP and the manifest feature is on, or wait; (c) do gap agents a person has installed show as "open in a terminal" cards or not at all. Recommendations: (a) yes if ACP; (b) wait, the feature freeze; (c) not at all in beta (a card that opens a bare terminal is a promise AgentMux features do not keep).

## 7. The decisions in one place (for "looks good")

| # | Question | Recommendation |
|---|---|---|
| D1 | An Omarchy card uses Omarchy's sign-in and account switcher (section 5) | yes; AgentMux's accounts only on ordinary cards |
| D2 | Antigravity in beta; cheap manifest agents; terminal cards (section 6) | Antigravity if ACP; the rest after beta; no terminal cards |
| D3 | Omarchy local models are a model source for Pi and OpenCode in beta (section 8) | yes, through Omarchy's own overlay command |
| D4 | The Omarchy skill is given to host agents only, never to container agents (section 9) | yes |
| D5 | No version gate; feature detection and the weekly watch (section 3) | yes |

## 8. Local models (item 4)

**Two kinds, different effort.**

1. **Omarchy's own local models (`omarchy models`), beta, for Pi and OpenCode.** AgentMux reads `agent-local/status.json` (read-only, capped) and lists each model whose `unit` is `active` as "Local on this computer: <recipe>" in the New Agent model choice for Pi and OpenCode. Starting such an agent runs `omarchy-models overlay <pi|opencode> <recipe>` and passes its three lines the way `omarchy agent --local-model` does (an extension and provider and model for Pi; the equivalent for OpenCode). AgentMux does not read the key file: the overlay refers to it and the harness reads it, as under Omarchy's own launcher. A model that is set up but stopped is listed greyed with "Start it in Omarchy: `omarchy models start <recipe>`"; AgentMux does not start containers. **Whether AgentMux's Pi and OpenCode harness commands accept those flags is not verified**; the build's first test on the Omarchy test machine decides, and if they do not, the fallback is a small AgentMux-owned provider entry written for the agent, still pointing at the same endpoint and key file.
2. **Ollama and LM Studio, beta, for Claude Code, Pi and OpenCode.** AgentMux's model-endpoint feature points a Claude Code agent at Ollama or LM Studio through environment variables. Pi and OpenCode read a server only from their own config, so AgentMux writes it before the agent starts: a Pi folder of the agent's own, or OpenCode's config in the process environment. The shared part is discovery: a read-only probe of `127.0.0.1:11434` (`/api/tags`) and `127.0.0.1:1234` (`/v1/models`), run when the picker opens, to list what is installed there as the same "Local on this computer" choices. The endpoint must be loopback; nothing else is probed.
3. **After beta:** a paired machine's or a Tailscale-shared model (`network.json`), the DGX Spark pairing, image, video, music and voice models (Omarchy has other apps for those), and any local model for Codex, Grok or Hermes. Those need an endpoint-and-key form AgentMux does not have; they are listed so nobody expects them in beta.

Local-model agents cost the person nothing: AgentMux shows "Local" and no price, consistent with the existing Local tag.

## 9. Skills, the Omarchy skill and the look (item 5)

- **Skills.** Already done for host agents: the Omarchy skills reach an agent as read-only skills named `omarchy:<name>`, and an agent's own wins. **No change.** A "From Omarchy" label is not in beta: no screen lists an agent's skills.
- **Container agents get no Omarchy skills, AGENTS.md or card.** The `omarchy` skill instructs editing `~/.config` and running privileged commands on the host; a container agent has neither the files nor, by design, the right. This is **D4**, and the picker simply does not show the group in a container workspace.
- **A safety line (what happens today).** The `omarchy` skill tells an agent to use `sudo` or `pkexec`. AgentMux adds no step of its own for these. An agent run from an Omarchy card has the permission mode of any host agent, which by default is Bypass: AgentMux does not ask before a command. A password asked by the system is then the only check, and some of Omarchy's own helpers ask for none from the local desktop session. A person who wants to be asked first picks a permission mode that asks.
- **The theme.** The look is the themes spec's and the visual-controls work's (#49305, #49306 and the follow-ups). This spec adds no colour, shape or token. The Omarchy picker group inherits the skin; the only visual change here is the preselected card's focus ring, which uses the existing focus token.

## 10. Beta scope and what is after

**Beta (in this build):**
1. The version and the data file for agents (section 3).
2. Resolve through the dispatcher, the handshake check and "Use AgentMux's copy instead" (section 4).
3. Sign-in on an Omarchy card: no config-dir override, the account line, "Sign-in needed" opens the login pane (section 5).
4. Preselect the default; the first-run button (section 6.1).
5. Hermes card and system source, when #49676 merges; Antigravity if the probe says ACP (D2).
6. Local models: Omarchy's models for Pi and OpenCode, and the Ollama and LM Studio discovery (section 8).
7. The tests in section 11 and the user docs page.

**After beta:** the manifest-added gap agents; OpenClaw and its gateway; the harnesses for Crush, Amp, Devin, MiniMax Code, Ori, Freebuff; paired-machine models; image and voice models; importing Omarchy skills into AgentMux's own skill store; a way to launch an Omarchy agent from outside AgentMux.

**Out of scope on purpose:** installing, updating or removing an Omarchy agent; reading or copying any credential; starting or stopping local-model containers; changing anything under `~/.config/omarchy`, `~/.agents` or Hyprland; an Omarchy minimum version.

## 11. Tests

**Unit and component (CI, no Omarchy needed):** the version reader (folder names, `omarchy-dev`, odd, missing); the data file against the Rust and frontend tables (a parity test, as the harness list has); `status.json` parsing with hostile input (oversized, wrong types, unknown `unit`); the dispatcher resolution with a temporary home; the handshake-failure card; the preselection (default present, absent, not installed).

**On a real Omarchy (a fresh Omarchy install on a Linux test machine and a clean Omarchy virtual machine on a Windows host, the same script on both):**
1. Fresh Omarchy; install AgentMux from the pacman repository or the package; open it. Pass: the group shows, the version is right, no default shows "Choose a default".
2. `omarchy default agent claude`; reopen the picker. Pass: Claude Code is focused; Enter starts it; the pane runs the Omarchy copy; no second copy appears under AgentMux's shared CLI folder.
3. For each beta agent (Claude Code, Codex, Grok, Copilot, Pi, OpenCode, DeepSeek Harness, Muse, Hermes): start it from its Omarchy card and run **one turn**. Pass: a reply, the "Signed in" chip right for a signed-in and a signed-out account, and for a signed-out one the login pane works.
4. Switch the Claude account in Omarchy's panel; start a new agent. Pass: it runs as the new account.
5. `omarchy models use` a small text model; start Pi from "Local on this computer". Pass: one turn answered by the local model; AgentMux never printed the key.
6. Install Ollama from Omarchy's menu, pull a model; the picker lists it; a Claude Code agent pointed at it answers one turn.
7. Break compatibility on purpose (point `PATH` at a stub CLI that fails the handshake). Pass: the card says so and "Use AgentMux's copy instead" works.

A matrix beyond this is not wanted; each is one run, and the whole is one session of about an hour.

## 12. Who touches what, and the order

- **Agent pane and picker (AgentX's area):** sections 6.1 and 5 item 2 and 3 change the picker and the empty state. AgentX is told in one line before the build starts.
- **Harness installs (Jory, #49676 for Hermes; the install code is `cli_handlers.rs`):** section 4 item 3 depends on the Hermes harness landing; nothing else here touches install code.
- **Omarchy test machines:** the Linux machine with Omarchy runs 11.1 to 11.6; the clean Omarchy VM is the second site.
- **The themes and visual-controls work (Rafe):** not touched.
- **Order of build PRs (each small, one reviewer pass):** (1) the data file, version and the Rust and frontend tables from it; (2) dispatcher resolution, the handshake check and the fallback card; (3) sign-in line and "Sign-in needed" flow; (4) preselection and first run; (5) local models and discovery; (6) the Hermes and Antigravity cards; (7) the docs page and the real-Omarchy run. The smallest visible win first is (4), then (2).
- **File size:** `omarchy.rs` is 270 lines and the handlers are small; new code goes in new modules (`omarchy/version.rs`, `omarchy/local_models.rs`, `omarchy/agents_table.rs`) to stay under the 1500-line ratchet.

## 13. Risks and unknowns, stated

1. **Whether each gap agent speaks ACP** is not verified. Section 6 treats it as a probe.
2. **Whether Pi and OpenCode accept Omarchy's overlay flags** under AgentMux's harness commands is not verified (section 8).
3. **How an AgentMux-started agent sees `PATH`** (section 4 item 1) is not verified; the dispatcher path is the fallback.
4. **Omarchy changes weekly.** The data file and the weekly watch contain it; a rename costs one table edit and one release.
5. **Hermes's home-runtime location** is read from Omarchy's installer script at build time and pinned; a change there is the first thing the weekly watch would catch.
6. AgentMux's own pinned CLI versions can differ from what `omarchy update` has put on the machine; this spec chooses "the Omarchy copy runs, with a handshake check" over "pin and refuse".
