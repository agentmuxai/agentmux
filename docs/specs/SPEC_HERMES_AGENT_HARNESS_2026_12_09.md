# Spec: Hermes Agent (Nous Research) as an agent harness over ACP

**Status:** active — approved 2026-12-09. PR 1 of 3 shipped in #9651 (the restored uv installer, the Hermes lock, the registry entry) and PR 2 in #9669 (the model menu from the `models` block with `session/set_model`, the `config.yaml` block for a custom endpoint, a recorded Hermes fixture); PR 3 is in review (the picker card, seed row, Local claim and Omarchy entry, with the live checks of section 11). **Corrected 2026-12-09 while building (marked [CORR]):** the pin is the PyPI wheel 0.19.0, not a GitHub archive, the uv installer is restored from the code deleted in #8940 (section 2), the probe of PR 2 settled the items marked [CORR] in sections 3 to 5, and the container install is not built (section 11).
**Author:** Jory, 2026-12-09. Read at `origin/main` `b55c5816` (0.60.66).
**The ask (2026-12-09):** add Hermes Agent, a widely used open-source agent from Nous Research, as a harness. A new feature during the freeze.
**Builds on:** `SPEC_ISOLATED_INSTALL_FOR_NON_NPM_CLIS_2026_11_05.md` (pinned uv, hashed venv), `SPEC_ACP_INTELLIGENT_COMPACTION_2026_12_03.md`, `SPEC_NINE_NEW_HARNESSES_2026_10_14.md` section 6 (the per-harness checklist), `SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md` (the prototype adapter's facts and its mock model).
Marks: **[code]** read in this repository, **[read]** from Hermes's own repository or docs on 2026-12-09, **[to test]** not checked: the build's first live check settles it. Nothing was installed or started for this spec.

## 1. The answer in one page

Hermes is an ACP harness on the path Grok, Pi, OpenCode and the DeepSeek harness already use: `hermes acp` speaks ACP over stdio and logs to stderr only [read]. So it is a `ProviderConfig` (`controller_type: Acp`, the standard tier, no custom controller), a pinned install, a catalog card and a docs page. Three things are not like the others:

1. **The one published package is old.** PyPI's `hermes-agent` is 0.19.0 of 2026-07-20 (`py3-none-any` wheel, `requires-python <3.14,>=3.11`, extra `acp` = `agent-client-protocol==0.9.0`) and nothing newer [read], while GitHub's latest is v1.0.0 of 2026-12-08 [read]. Its own installers are `curl | bash` and `irm | iex` [read]; AgentMux never runs a vendor script. **[CORR]** The first draft pinned the GitHub archive of the newest tag. Tried read-only, that does not hold: the tag is a 113 MB monorepo archive, its `pyproject.toml` resolves only with the vendor's own uv overrides (a Pillow clash) and has a git dependency, and 1.x expects an install stamp and its own package manager that its installer sets up, so a plain build of the tree runs as version 0.0.0 with an updater. So v1 pins **PyPI 0.19.0** through the pinned uv (the Aider and Kimi path, wheels only, every file hash-checked); a newer pin is a one-line bump when Nous publishes one to PyPI.
2. **The models arrive in Hermes's own shape**, `provider:model` ids [read], and may not be in the `configOptions` that the Model and Effort menu reads (section 4).
3. **Hermes carries its own gateway, cron, memory and Kanban.** v1 runs only `hermes acp`: no gateway, no messaging platforms (section 6).

## 2. Install and detection

| | |
|---|---|
| Source | The PyPI wheel `hermes-agent` 0.19.0 and its 65 dependencies, one hash-locked requirements file in `backend/cli_locks/hermes-0.19.0.txt` (`uv pip compile --universal --generate-hashes`, extra `acp`), installed `--require-hashes --only-binary :all: --no-deps` into a venv made by the pinned uv with `--managed-python`. **[CORR]** That installer (`cli_uv.rs`, the uv download, the lock hooks) was deleted from main in #8940 with Aider and Kimi, so the build's first PR restores it from the parent of that commit, adapted to main, with one entry: Hermes. |
| Python | 3.12 (inside the wheel's 3.11 to 3.13), the interpreter uv fetches and the lock was resolved for. |
| Platforms | Windows x64, macOS arm64 and x64, Linux x64 and arm64: a dry-run install with the lock found a wheel for every package on each. **Windows arm64 has none** (no `cryptography` wheel), so the install fails there with uv's own message. The vendor calls native Windows early beta (a prototype adapter's notes); the live check settles it. |
| Detection | `hermes` in the venv's `Scripts/bin`; `hermes --version` prints "Hermes Agent v<ver> (<date>)" (the prototype adapter's version parser) [code]; `known_install_paths` also looks at `%LOCALAPPDATA%\hermes` and `~/.hermes/hermes-agent` for a person's own copy, used only when they pick "Use the CLI on my PATH". |
| Updates off | Hermes checks for updates and installs optional packages lazily. The environment sets `HERMES_DISABLE_LAZY_INSTALLS=1` (the prototype adapter [code]) and writes the update-check cache as fresh, as his adapter does; the pin holds, and a bump is a PR with new hashes. |
| Container | A container agent installs the same pinned wheel and lock into its volume at start through `container/cli_release.rs` (the route aider and kimi used, 5d of the isolation spec, deleted in #8940 with the uv installer; restored in the build's third PR). The container gate stays `has_container_image` (claude only today; F1 of the curation spec), so v1 is native; the container route is the build's second PR. |
| PATH installs | Never run: no `install.sh`, no `install.ps1`, no `hermes update`. |

## 3. Launch over ACP

- **Command:** `hermes acp` (`launch_args: ["acp"]`, `cli_command: "hermes"`), with `hermes-acp` and `python -m acp_adapter` as equivalents [read]. `hermes acp --check` verifies the ACP dependencies and `--version` prints the version: both are used by the install's "does it run" check, in place of a probe that needs a model.
- **Registry entry** (the checklist of section 6 of the nine-harness spec): id `hermes`, `styled_output_format: "acp"`, `auth_config_dir_env_var: "HERMES_HOME"` with `auth_dir_name: "hermes"` (Hermes keeps `.env`, `config.yaml`, `skills/` and `state.db` there, default `~/.hermes` [read]), `startup_instructions_filename: AGENTS.md` and the same name in `native_instruction_sources` [to test: that Hermes loads AGENTS.md from the folder it runs in]. The frontend `catalog.ts`, `cli-catalog.ts` card, logo, seed row, aliases (`hermes-agent`) and the hard-coded test lists follow the checklist.
- **MuxAPI** reaches it as for every ACP harness: the `agentmux-mcp` entry in `session/new` `mcpServers` [code]. **[CORR, probed 2026-12-09 on 0.19.0]** it accepts a stdio entry in `mcpServers` and refreshes its tool surface after registering it.
- **Permissions:** Hermes offers allow once, allow for the session, allow always and deny [read]; the controller's rule (`allow_always`, else `allow_once`) already picks one [code].
- **Per-agent state:** `HERMES_HOME` is the identity's folder under `shared/providers/hermes/`, so two agents of one account share the sign-in and the session store, and nothing of a person's own `~/.hermes` is read or touched.
- **Sign-in:** Hermes advertises a terminal auth method, `--setup` [read]. v1 uses the harness's existing sign-in surface (the card's login command, `hermes setup --portal` for Nous Portal, `hermes model` for a key), not an in-pane ACP terminal auth. **[CORR, probed]** signed out, with no provider configured, `session/new` answers error -32603 "Internal error" with `data.details` "No LLM provider configured. Run `hermes model` ...", after about fifteen seconds; it is not the "Authentication required" of other harnesses, so the pane shows the harness's own error text.

## 4. What Hermes reports into the Model and Effort menu

`harness_options.rs` reads `configOptions` with category `model` and `thought_level` and shows what the harness said last [code]. Hermes's docs say its ACP clients get a model picker with `provider:model` ids (and `custom:<name>:<model>`), applied to one session, and a "Service tier" option (Normal, Fast, Auto, Cold, Ultrafast) that applies from the next turn; they name no effort option [read].

- **Model:** if the answer carries the model in `configOptions`, nothing changes. If it carries it only as the older `models` block (`availableModels`, `currentModelId`), the build adds that as a fallback source in `options_of`, still "whatever the harness said", no model names in our code. **[CORR, probed]** Hermes 0.19.0 sends the older `models` block only (`availableModels[]` with `modelId` such as `openrouter:<slug>` or `custom:<model>`, and `currentModelId`) and no `configOptions`, and takes `session/set_model` (an empty answer, whatever the id: AgentMux checks the id against the list itself); `session/set_config_option` answers an empty option list. The build reads the block as the model select and switches with `session/set_model` (PR 2, `harness_options::options_in`, fixture `hermes-0.19.0-custom-endpoint.jsonl`). With an OpenRouter key it lists 45 models; with a custom endpoint it lists none, so the model of that route is the one the agent names.
- **Effort:** shown only if Hermes announces a `thought_level` option. The service tier is not effort and is not mapped in v1.
- The per-pane choice is applied again at each session open (`agent:harness-choice`) [code].

## 5. Models and keys

Keys are never in chat or in the definition: a variable that looks like a credential holds `vault:<entry id>`, replaced at launch by the Vault entry, registered with the transcript withholder [code, `spawn_env/vault_refs.rs`].

| Route | How it reaches Hermes |
|---|---|
| **OpenRouter** (including the free models) | Hermes's own provider `openrouter`, key in `OPENROUTER_API_KEY=vault:<id>` **[CORR, probed]**: with only that key in its environment Hermes picks `openrouter` itself and lists its models; nothing is written to its files, and the pane's model is moved with `session/set_model`. The model id is `openrouter:<slug>`, written from the same route catalog the other harnesses use, so a free model is picked once for every harness. OpenRouter is allowed again (Global Memory, 2026-12-09). |
| **Any OpenAI-compatible endpoint**, including a local Ollama server on the network | Hermes's `custom` provider: `model.provider: custom`, `model.base_url`, and `OPENAI_API_KEY` (the prototype adapter wrote exactly this against a mock and it ran [code]). **[CORR, probed]** Hermes ignores `OPENAI_BASE_URL` in its environment (started with it and `HERMES_INFERENCE_PROVIDER=custom` it still pointed at OpenRouter's address with an empty model, where an `OPENAI_API_KEY` would be sent), so AgentMux writes the `model:` block from the agent's `OPENAI_BASE_URL` and `HERMES_MODEL` at launch (PR 2, `hermes_model_block.rs`) into a `HERMES_HOME` of the agent's own, `<the account's Hermes home>/agents/<the agent's uid>`, because the account's home is shared by all its agents and one agent's endpoint must not be written where another reads; an agent with no endpoint keeps the account's home and nothing is written, and the own home holds no sign-in of the account (the custom route needs none). It is a textual edit between two comment lines of its own: the person's text is kept byte for byte, nothing is written when the file has a `model:` key of the person's or is not one plain mapping, and a second launch with the same answer writes nothing. The endpoint is a setting of the agent, a key is a Vault ref. |
| **Nous Portal** | The person's own sign-in (`hermes setup --portal`, OAuth) in the identity's folder; AgentMux holds no Portal credential and runs nothing on the Portal. The Tool Gateway (search, images, TTS, cloud browser) is the person's subscription and is not promised. |
| Anthropic, OpenAI, Bedrock, others | Whatever Hermes lists; v1 documents the three above and the card says the rest depend on the key the person gives. |

The model route of the gateway (srv's, for Claude Code) does not serve Hermes in v1: Hermes has no base-URL variable we know of, so a gateway route would be a `custom` provider pointed at srv's gateway, which is a separate decision. [open question 2] **Decided 2026-12-09:** it does, through the Chat Completions endpoint of `SPEC_MODEL_ROUTES_ON_EVERY_HARNESS_2026_12_09.md`.

## 6. The gateway and everything else Hermes does

- **v1 starts `hermes acp` and nothing else.** The messaging gateway (`hermes gateway`: Telegram, Discord and the rest [read]) is never started by AgentMux, and its setup is not offered. The desktop app (Electron, whose gateway outlives it, per Hollis) is out.
- **No orphan:** the ACP harness's children are ended with it (`process_tracker`, orphan-child cleanup) [code]. The build's live check is the prototype adapter's tree rule: after the agent stops, no `hermes`, `python` or Node process of the venv remains; any helper `hermes acp` starts on its own (a browser, a memory provider, a cron ticker) is found by that check and either switched off in `config.yaml` or added to the tracked tree. [to test]
- **Overlap with ours, switched off or left alone in v1:** Hermes Kanban and cron (ours are the Kanban and Schedule, MuxAPI), its memory and `skills/` (ours are Memory and the startup file; Hermes's own stay in its folder and are not synced), computer use and the Tool Gateway (not promised). Toolsets are narrowed with `platform_toolsets.acp` in the written `config.yaml` only if the live check shows a toolset that fights ours. [to test]

## 7. Compaction, fork, fresh, history, as the ACP path stands

| | |
|---|---|
| `Agents fresh` | Works (`start_fresh_session`, any ACP harness) [code]. |
| `Agents compact` | Offered only when Hermes announces a command named `compact` in `available_commands_update` [code, compaction spec section 4.3]. **[CORR, probed]** Hermes announces `compact` ("Compress conversation context"), so compaction is offered with no change; it also announces `help`, `model`, `tools`, `context`, `reset`, `steer`, `queue` and `version`. |
| Context size | From `usage_update` (`used`, `size`) if Hermes sends it; the docs name no token reporting [read: not covered]. **[CORR, probed]** it sends `usage_update` (`used`, `size`) right after `session/new`, so the context reading works. |
| Resume after a restart | `session/load` or `session/resume` if `initialize` offers it; Hermes persists sessions in `state.db` and lists, loads, resumes and forks them [read]. The controller restores the saved session id when the harness offers it [code]. |
| Fork | Hermes can fork a session [read]; AgentMux's ACP path has no fork action, so v1 has none. |
| History | AgentMux's transcript is recorded from the stream, so History and Audit work as for any ACP harness; no native-history import for Hermes [code, the custom-harness default]. |

## 8. Picker, docs, tests, and what is out of v1

- **Tier:** `FirstClass` (the only built-in tier since #9209 removed Preview) [code], set only once the live check passes on all three systems; until then the entry is not in the picker.
- **Picker:** a card with Hermes's name and a plain blurb (no claim of "uses your plan": the account is the person's Portal or their own key), Free and Local tags from `provider-access.ts` only where the route is free or local.
- **Docs page** in agentmux-docs: install, sign-in, the three routes, what v1 does not start. Unreleased code, so the PR carries the `hold` label and waits for the release.
- **Tests:** the registry and `catalog-parity` tests; the install pin test (every platform has a hash of the right length, the lock has hashes and no URL sources); a recorded `session/new` and `initialize` fixture from the live check, fed to the handshake test; the options fallback of section 4; the config merge of section 5 (never replaces, keeps the person's keys); the `vault:` ref case; the process-tree check after stop. The live check uses a mock model (no key, no Portal) on Windows, macOS and Linux, as a feature test.
- **Out of v1:** the desktop app, the gateway and messaging, Hermes Kanban and cron, fork, effort unless announced, the gateway route (open question 2), Windows arm64 if a wheel is missing, a container install (the second PR).

## 9. Build plan (the build task, after approval)

| PR | What |
|---|---|
| 1 | **[CORR]** Restore the uv installer (`cli_uv.rs`, its tests, the pinned uv, the hooks in `cli_download`, `cli_install` and `install_handlers`) with the one Hermes lock; the registry entry, `known_install_paths`, the card and catalog, the seed row, tests; this spec. Native. |
| 2 | **[CORR]** Shipped in PR 2: the Model fallback and `session/set_model` (the fixture needed it), the `config.yaml` block for the custom endpoint (the OpenRouter route needs no file), a Hermes `session/new` fixture; compaction needed no change. |
| 3 | The container route, the docs page (held), the live checks recorded in the PR bodies. |

## 10. Open questions

1. **The pin.** **[CORR]** Approved as a GitHub release archive; changed to PyPI 0.19.0 for the reasons in section 1 (the archive does not install without the vendor's own tooling). PyPI is almost five months behind; a newer pin follows when Nous publishes one, and the 1.x line needs a spec of its own if it is wanted sooner.
2. **Should the gateway route (srv's) serve Hermes?** Recommended no for v1: the three routes of section 5 cover the ask, and a gateway route is a second spec.
3. **First-class on the day, or hold the picker entry until all three systems pass the live check?** Recommended: hold, as section 8 says; native Windows is called early beta by the vendor.

## 11. Live checks and what PR 3 ships

**[CORR]** The live check is a script that installs exactly the lock of section 2 on the computer and runs `hermes acp` against a stub OpenAI-compatible model on localhost, with no key and no network: 13 checks (version; `initialize`; session load or resume offered; `session/new`; the model in the `models` block; `compact` announced; `usage_update`; an MCP server accepted in `session/new`; a prompt turn ending with a stop reason; the stub's words arriving as message chunks; the project's `AGENTS.md` reaching the model; `session/set_model`; no child of Hermes left after it is stopped). It passed 13 of 13 on Windows 11 x64, macOS 26 arm64 and Ubuntu 26.04 x64; `session/new` took 1 to 5 seconds. It settles that Hermes loads `AGENTS.md` from the folder it runs in, so the registry's `startup_instructions_filename` stands.

A second run drove AgentMux itself on Windows 11 x64 (a dev build of main, an isolated home): the install through the app's install flow took about 18 seconds (AgentMux's own `uv`, its own Python 3.12, the venv under `shared/cli/hermes/0.19.0/`), and polling for new processes every 40 ms saw no console window (every `uv`, `python` and `hermes` process had no window when first seen). An agent with `OPENAI_BASE_URL` and `HERMES_MODEL` in its environment opened a session in its own home (`shared/providers/hermes/agents/<uid>/config.yaml`, the block of section 5 and nothing else), the model menu showed `mock-model`, and a prompt got the stub's answer; stopping the agent left no `hermes` or `python` process of its venv. Two things it showed: opening an agent of a provider that is installed through uv, with no prior install, fails with `CLI_NOT_AVAILABLE` naming an npm path, because the open step auto-installs only providers with an npm package (the card's install flow is what installs it, so a person is not affected; a headless spawn is, and is filed as its own fix); and an agent with no endpoint and no provider of its own shows Hermes's error, which PR 3 now prints with its reason (`data.details`: "No LLM provider configured. Run `hermes model` ...") instead of "Internal error" alone.

PR 3 adds what the earlier PRs held back: the picker card, the seeded agent row, the Local claim for a custom endpoint, and the Omarchy entry. The container install is not built: every ACP harness is host-only and the card says so, so restoring the container uv route would be code for a feature the card does not offer; it is a later PR if container ACP arrives. The docs page ships in the docs repository once a release carries the card.
