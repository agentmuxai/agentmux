# Architecture roundup: srv, harness and shared crates

**Status:** analysis. A report only; no code changed by it. Read from `origin/main` at commit `a0ee64d2bb` (2026-12-13).
Scope: `crates/srv-core`, `crates/srv`, `crates/common`, `crates/mcp`, `crates/launcher`, `crates/bashwrap` and, where a flow crosses into it, `crates/cef`. The frontend is a separate roundup.

Method: git history since 2026-11-01, then read-only code surveys of four areas (harness lookup/spawn/kill, sign-in and credentials, messaging/LAN/tasks/updater, dead code). Nothing was built or run. Every item cites `file:line`. An item marked *unconfirmed* is reasoned from the code and was not reproduced. Dead-code checks are whole-word searches over `crates/*.rs`; they can miss use through macros, generated code or string dispatch, so each deletion needs a compile.

## 1. Inventory since 2026-11-01

Size of the tree now (Rust lines): `srv-core` 660k, `srv` 357k, `cef` 119k, `launcher` 43k, `common` 34k, `mcp` 32k, `bashwrap` 13k. There were about 3,770 commits since 2026-11-01. The `srv-core` crate was split out of `srv` on 2026-11-15, so a count of "files added" overstates new work; the table below compares module names under `srv-core/src/backend` with `srv/src/backend` as of 2026-11-01. A few rows (for example `lan`, `update`) are moves of a module that existed in another directory, so read the line counts as "present now", not "written since".

| Module (`srv-core/src/backend/…`) | Lines | What it does | Tests |
|---|---|---|---|
| `memory` | 15.1k | agent memory, dreams, native-memory adoption | 16 files |
| `lan` | 14.9k | LAN discovery, pairing, firewall, peer keys | 3 |
| `tmux_control` | 9.0k | tmux control-mode client for terminal panes | 13 |
| `update` | 7.7k | update check, download, verify, unpack, handover, rollback | none by file name |
| `user_sync` | 6.4k | account and settings sync | 8 |
| `model_gateway` | 5.9k | route models (OpenRouter, Bedrock and similar), free-limit and credit handling | 3 |
| `tower` | 5.4k | tower / remote overview | none |
| `widget` | 3.7k | widget install, catalog, SDK | 2 |
| `tmux` | 3.2k | tmux panes | 10 |
| `gpu` | 3.2k | GPU / local model detection | 2 |
| `chat` | 2.4k | chat store and bridges | none |
| `agent_archive` | 2.3k | portable agent file, transcript export | 3 |
| `spawn_env` | 2.1k | environment for spawned agents | none |
| `agent_move` | 1.8k | move an agent between machines | 4 |
| `remote_panes` | 1.6k | panes of agents on other machines | none |
| `record` | 1.1k | per-agent record of tool calls and flags | none |
| `mem_census` | 1.0k | memory census | none |
| `jekt_v2`, `jekt_seal`, `jekt_receipts`, `jekt_services` | 2.1k together | version 2 of the agent message protocol: markers, sealed bodies, receipts, service senders | none by file name |
| `cli_download`, `cli_uv`, `claude_native_bin`, `cli_install` | about 1.7k | harness CLI install and pins | 1 each |
| `agy_signin`, `account_usage`, `route_credits`, `dsh_key` | about 1.3k | per-provider sign-in and usage | partial |
| `pr_flow`, `task_flow`, `message_flow`, `reviews`, `kanban*` | about 1.2k | pull-request, task and message flow feeds into the Kanban | 1 each |
| `quiet_watch`, `quiet_remote`, `stall_watch`, `panic_watch` | about 2.3k | liveness and quiet-agent watchers | 1-2 |

In `crates/srv/src/server`, the additions are the browser-driving routes (`browser_*`, `streamed_browser`: about 7.4k lines), the app API (`app_api`: 13.5k), the Drone / job runners (`drone_*`), the account episodes (`account_episodes`), the people/atlas views, the LAN gate and pairing (`lan_gate`, `lan_pairing`) and the remote operations (`remote_ops`).

"Tests = none" means no sibling test file by name; inline `#[cfg(test)]` modules were not counted. The ones with the largest size and no tests by name (`update`, `tower`, `chat`, `spawn_env`, `remote_panes`) are the first to add tests to before any refactor.

## 2. Overlapping mechanisms

### 2.1 Finding, installing and spawning a harness CLI

One intended lookup exists: `srv/src/server/cli_handlers.rs:1026` `locate_provider_cli` → `:1044` (custom path, then PATH via `:1073`, then AgentMux's own install via `cli_install.rs:224`). Around it:

- Three more path searches: `cli_handlers.rs:1145` `which_candidates` (spawns `where`/`which`, filters to `.exe/.cmd/.bat`, `.ps1` is never matched), `tool_store.rs:235,256` (a second spawned `where`/`which`) and direct `which::which*` calls at `install_handlers.rs:351`, `acp_prelaunch.rs:110`, `mcp_folder_rule.rs:269`, `providers_custom.rs:216`, `lsp/supervisor.rs:197`, `blockcontroller/acp_mcp.rs:146`.
- `tool_store::system_path_of` takes the first line of `where` output with no extension filter. `spawnable_candidates` (`cli_handlers.rs:1170`) exists to avoid exactly that (an extension-less npm shim), so the two disagree.
- `cli_handlers.rs:291` `npm_is_available` runs a bare `where npm` on the process PATH, not `effective_path()`. After a mid-session Node install, `resolve_tool_path` finds npm but the install is refused with "requires Node.js/npm" (*unconfirmed*).
- `install_handlers.rs:392` `installed_bin_in` repeats `cli_install.rs:171` `installed_bin` with different extensions and no `has_native_stub` check. `install_task.rs:251` bolts that check on separately and `:323` omits it.
- Install kinds: npm pin (`cli_install.rs:394,501`), downloaded binary (`cli_download.rs:203,281`), Python venv (`cli_uv.rs:75`), per-container (`container/cli.rs:14`, `container/shared_cli.rs`), and helper tools from `config/tools.lock.json` (`agent_tools.rs:57`). They share the pin registry but not the "is it complete" marker logic.

Spawn. The shared factory is `common/src/cli.rs:25` `make_cli_cmd` (no-window flag, `.cmd` shim → `node script` or real exe via `:84,:114`, then `pane_env.rs:382` sanitizing). Agent panes, headless one-shots and the version/auth probes use it. These do not:

- `srv/src/server/identity_auth_spawn_steps.rs:156-180` `spawn_piped_child`: `Command::new(cli_path)`, no shim resolution. Its own auth poll in `identity_auth_spawn.rs:122` does use the factory.
- `mcp_probe.rs:~140` and `tool_store.rs:302` `probe_version_inner` (also reached from `cli_install.rs` `probe_installed`): raw `Command::new`.
- `agents/runner.rs:~215-249` builds the Drone CLI from `bin` directly.
- The PTY path refuses an unparseable shim (`shell/spawn_command.rs:103`); the piped factory falls back to the raw path. Same file, two behaviors.
- `no_window()` is re-applied by hand at about six sites that already go through the factory.

Result: on Windows, an npm `.cmd` sign-in can spawn the raw wrapper on one path and the resolved script on another (this is the class behind a blank sign-in window opened from a `.cmd` wrapper).

### 2.2 Killing a process tree

Five mechanisms: the tracker (`process_tracker/windows.rs:60` job object, `cgroup_linux.rs`, `scan.rs`), `common/src/process.rs` (`kill_pid:98`, `kill_process_group:138`, `force_kill_tree:189`, `start_kill_child_and_group:216`), `acp_spawn.rs:405` `reap_children_of`, `agent_resources.rs:218` (a second function also called `force_kill_tree`), and `shell/lifecycle.rs:~560-700`. Gaps:

- Piped login in srv: `spawn_piped_child` has no process group and no tracker. Cancel (`identity/auth_session.rs:454,479`) aborts the task and relies on `kill_on_drop`, which kills the direct child only. On Windows a node child behind a `cmd.exe` shim can keep its OAuth callback port (*unconfirmed*).
- Piped login in cef: Cancel and timeout use `child.kill()` (`cef/src/commands/cli_login.rs:298-300`), the direct child only; the PTY branch uses `kill_pid`, which is `taskkill /T` on Windows. The doc comment at `cli_login.rs:1220` says `kill_pid` kills the tree, true only for the PTY branch.
- Unix `kill_pid` (`common/src/process.rs:109-119`) sends one SIGTERM to one pid, no group, no escalation. `kill_process_group` exists and is not used by the login paths.
- `signal_unreaped_group` is a no-op off Unix (`process.rs:247`). Ambient, headless-task and dream one-shots cancelled on Windows kill only the parent (*unconfirmed whether the launcher job covers them*).
- Cancel never closes a terminal-mode login window (`cli_login.rs:961-984`); on Windows the `cmd /k` console stays open at a prompt.

### 2.3 Sign-in launchers

Two complete login engines: `cef/src/commands/cli_login.rs` (pipe `:90-322`, PTY `:580-882`, device codes `cli_login_device_code.rs`, terminal `:1080-1218`) and srv's `identity_auth_spawn.rs` / `identity_auth_spawn_steps.rs` (pipe `:78`, PTY `:309`) with `identity/auth_patterns.rs`. Both do PTY setup, cursor-query answers, URL capture, reaping and a confirm step.

- Device-code and URL parsing is copied: `cli_login_device_code.rs:21-50` repeats `auth_patterns.rs:158-178`. `common/src/login_pty.rs:171` matches any URL containing "auth" and does not trim trailing punctuation; `auth_patterns.rs:248` trims it. The two sides can disagree on a code or URL.
- The login command per harness is written in three places: the frontend provider catalog, `remote_ops/signin_ops.rs:50` (claude and codex only) and the terminal launcher. Codex already differs (`--device-auth` remote, plain `login` in the catalog).
- `cli_handlers.rs:649` `run_cli_login` returns empty and spawns nothing (dead; see section 3).
- Comments in `cli_login.rs` still mention retired providers.

### 2.4 "Is this account signed in?"

At least eight independent checks: `cli_handlers.rs:453-498` (runs the CLI, 10 s, `loggedIn` JSON or exit code), `:518-614` (claude credentials-file fast path), `identity/resolver/oauth_probe.rs:178-299` (file reads), `cli_sign_in_files.rs`, `cli_handlers/acp_sign_in.rs:75` (Copilot, asks over ACP), `agy_signin.rs:172` (`agy usage`), `identity_auth_spawn.rs:107-138` (post-login confirm), `credential_watch.rs:97` (claude only, needs two looks), `account_episodes/fresh.rs:29`, `inject_steps.rs:449-502` (one probe at spawn).

Failure modes found:

- `cli_handlers.rs:456` tests `cli_path.to_lowercase().contains("claude")`. A codex binary under any folder whose path contains "claude" gets the claude credentials-file gate and reads as signed out. Two other ways to tell a provider from a path exist (exact stem `agy` at `agy_signin.rs:79`, stem prefix at `cli_sign_in_files.rs:28`).
- The Copilot 403 case ("not authorized to use this Copilot feature", read as signed out, leaving a finished login unconfirmed) is fixed in `acp_sign_in.rs:35-56`: only the harness's own sign-in refusal means signed out. The pane-side classifier still has an `unauthorized` rule (`failure_rules.rs:308`) that can classify the same text as an Auth failure (*unconfirmed*).
- `agy_signin.rs:177` reads any non-zero exit, timeout or network failure of `agy usage` as not signed in. `key_validator.rs:95-185` maps any non-2xx or network error to `invalid` (whether that is ever stored is unconfirmed).
- `failure_rules.rs:381-385` `usage_limit` matches bare "quota", "billing" and "insufficient", so "insufficient permissions" reads as a plan limit. A free-model daily 429 carries kind `rate_limit_error` (`model_gateway/free_limit.rs:36`), which matches the transient rule (`failure_rules.rs:98`) before the quota rules (*unconfirmed*).
- `oauth_probe.rs:195-231` and `cli_sign_in_files.rs:99` turn an unreadable or half-written credentials file into NeedsReauth. `inject_steps.rs:465,482-502` stores that once; `fresh.rs:31` does not re-read an account already marked needs-reauth and `credential_watch.rs:77` covers claude only, so a misread codex, grok, muse or agy account can stay marked until a new sign-in (*unconfirmed*).
- The status `expired` counts as blocked in `app_api/agent_spawn.rs:576` and `agent_handlers/identity/accounts.rs:132`, but `account_episodes/login_expiry.rs:50-53` says `expired` is lost only when the provider refused it; `account_episodes/moves.rs:53` accepts only valid or ok, so these accounts are also skipped as failover targets. The same `matches!("expired"|"needs_reauth"|"invalid")` is written three times (`login_expiry.rs:44`, `accounts.rs:132`, `agent_spawn.rs:576`).

Credential locations are listed in six places (`cli_login.rs:1007`, `oauth_probe.rs:65`, `cli_sign_in_files.rs:35`, `sign_in_withhold.rs:26`, `codex_models.rs:17`, `cli_handlers.rs:617`). `capture_cred_baseline` (`cli_login.rs:1007`) knows `auth.json` for codex and grok and `.credentials.json` for everything else, so for muse, agy and Copilot it watches a file that is never written and `credential_changed` stays false.

### 2.5 Usage and limit parsing

- Claude's `rate_limit_event` is parsed twice: `agents/limit_reset.rs:49` and `backend/account_usage.rs:118`.
- Reset times from text: `limit_reset.rs:182` (codex) and `:205` (claude).
- Failure text rules: `agents/failure_rules.rs:35-425`, helpers in `failure.rs`. ACP: `blockcontroller/acp_quota.rs:18`. Route models: `route_credits.rs`, `model_gateway/free_limit.rs:20`, `model_gateway/bedrock.rs:209-219`.
- Gaps: no codex rate-limit window reader, no Gemini or Copilot usage reader, no plan-name parsing; `agy usage` output is dropped after the sign-in yes/no.

### 2.6 Message delivery and the Jekt marker

- Two admission pipelines: local/LAN `reactive.rs:559` `admit` (host HMAC `:147`, review-notice `:193`, LAN `:232`, cross-channel `:317`) and the WAN pull `muxbus/cloud_subscriber/delivery.rs:141` with `delivery_steps.rs` (`verify:238`, `open_envelope:478`), which does not call `admit`. The per-signature replay store is on the first; the WAN path relies on `wan_seen_sigs` (`storage/wan_identity.rs:205`) and an in-memory review-notice guard (`cloud_subscriber/reagent_age.rs:80`) that resets on restart (*which is decisive: unconfirmed*).
- Freshness windows are separate constants (`reactive.rs:128,179,218,292`, `cloud_subscriber.rs:88`, `common/src/jekt_sign.rs:476`, `app_api/service_notice.rs:30`). The HTTP review-notice check (`reactive.rs:193`) lacks the relay-accepted-time rule of `reagent_age::age_ok`, so a late genuine notice can read `SIG=invalid` on one path and `verified` on the other.
- Marker building: `reactive/sanitize.rs` builds jekt, broadcast, user, chat, kanban and supervisor markers separately; the jekt one is a chain `wrap_jekt_message:495` → `with_files:658` → `full:797` → `v2_full:851` with 23 positional parameters. Three production callers each hand-copy about 20 fields (`reactive/handler.rs:890`, `reactive/held_request.rs:110`, `jekt_echo.rs:134`). `held_request.rs:110` passes no v2 and no person, so a held or inbox preview can show a different version, trust or person than the real delivery; the echo's `ESCALATE` can contradict `TRUST`.
- Trust is computed in `jekt_trust` (`sanitize.rs:541`) and, for WAN, again in `v2_full`, `wan_verdict:578`, `delivery_how:596`, `jekt_origin:605`.
- Signing: `common/src/jekt_sign.rs` has three near-identical sign/verify pairs (host `:72/82`, LAN `:152/174`, channel `:247/275`) plus the v2 variants; `reactive/lan_v2.rs:148,296` re-signs at the origin with the same two signatures that the MCP sender makes (`mcp/src/identity.rs:329`), so two places must change together when a field is added.
- Held and queued messages live in about nine places (`jekt_hold.rs:173`, `jekt_cold.rs:148`, `reactive/peer_hold.rs:70,88`, `jekt_held.rs:200`, `jekt_inbox.rs:60`, `person_hold.rs:49` (in memory), `reactive/held_notes.rs`, `quiet_remote.rs:158` (in memory), `chat_outbox` in `storage/chat.rs:89` and `chat_lan.rs:441-514`). The in-memory ones lose their content on restart.
- Entry points into `inject_message`: `jekt_entry.rs`, the legacy `/api/bus/*` handlers (`messagebus.rs:106-195`), `websocket.rs:641`, `widget_access_handlers.rs:180`, `app_api/service_notice.rs:119`, `jekt_endpoint.rs:166`, the WAN pull and the MCP sender. No caller of the `/api/bus/*` routes was found outside tests, `websocket.rs` and `jekt_entry.rs`; external clients were not checked.

### 2.7 LAN peers and keys

- Finding a peer by hostname is hand-written in at least seven places: `remote_ops/send.rs:76` (the fullest), `quiet_remote.rs:47`, `reactive/peer_hold.rs:41`, `remote_ops/audit_ops.rs:66`, `app_api/remote_pane_view.rs:47`, `app_api/tower_pane.rs:39`, `backend/swarm_remote.rs:411`. Two installs with one hostname can match differently per path.
- Request authentication has five layers (shared `lan_key` `auth.rs:245`, install envelope `lan/envelope.rs`, per-agent jekt signatures, remote-op signed JSON `remote_ops/op.rs`, pairing and sealed chat). The LAN gate (`lan_gate/classify.rs`) is separate from `reactive/lan_signer.rs`, the shared judge for jekts and remote ops.
- Pin and key tables: `lan_peer_pubkey_pins`, `lan_peer_uid_pins`, `lan_peer_pin_installs`, `wan_identity` (pairings, shares, revoked), `agent_{jekt,lan,wan,uid}_keys`, `host_lan_keys`.

### 2.8 Tasks and the Kanban

- One task is two rows (`db_work_queue` `migrations/store_schema.rs:344` and `db_work_cards` `work_schema.rs:75`) joined on `work_id`. History is two tables (`db_work_events`, `db_board_events`); pull-request state is three (`db_work_prs`, `db_work_card_prs`, `db_work_pr_unmatched`) plus `cards.pr_url`. Three tables hold short expiring posts (`db_work_claims`, `db_coord_posts`, `db_bulletins`).
- `WorkQueueChanged` is published from about 20 hand-placed calls in `work_queue.rs:47` plus `blockcontroller/watchdog.rs:131`, `jobs/incidents.rs:546`, `kanban.rs:76`, `vault/expiry.rs:336`. `work_event_add` has 11 callers. Direct card writers that bypass the shared path: `drone/executor/blocks/task.rs:133`, `job_actions.rs:230`, `jobs/incidents.rs:441`, `vault/expiry.rs:253`. A card changed there may show no history line or no UI refresh.
- Three separate in-memory flow feeds (`pr_flow.rs:278`, `task_flow.rs:95`, `message_flow.rs:97`). Pull-request state reaches a card by two routes (signed notices and a watcher); whether they can conflict was not confirmed.

### 2.9 Updater, history, secrets

- Version comparison: canonical `common/src/update_manifest.rs:393` `version_core`, with an identical copy in `migrations/carry_forward.rs:49`, identical `is_plain_version` in `update_manifest.rs:141` and `update/signed_source.rs:68`, three `is_newer` wrappers (`check.rs:367`, `signed_source.rs:57`, `agentmux_cli/upgrade_apply.rs:63`), near copies (`old_versions.rs:255`, `update/prune.rs:39`, `container_update.rs:105`, `doctor.rs:338`, `acp_prelaunch.rs:75`) and a different rule at `lan/discovery/one_per_instance.rs:122` (splits on any non-digit, so a local `+g…` build can rank above its release). The launcher has its own copies too.
- Download: `update/download.rs:485-512` and `cli_download.rs:447-512` are the same stall-timeout, size-cap and sha256 stream loop, each with its own 60 s constant.
- History: the transcript tree (`transcript/*`) plus `agent_session/archive.rs`, `session_archive.rs` (gzip of a block's output), `agent_archive/`, `history/index.rs`, `history_registry.rs`, `storage/history.rs` (`agent_history_*`, called only from `agent_handlers/history.rs:28,61`), `continuity*`, `provider_sessions.rs`. Whether the gzip archive still holds live data was not confirmed.
- Sealing and secrets: hand-rolled ring AEAD seal/open in `vault/seal.rs:106-138`, `vault/sync_seal.rs:85-127` (same layout and a duplicate `aead_key`), `jekt_seal.rs:152-214`, `lan_seal.rs:103-161`, `srv/src/server/jekt_cloud.rs:38-63`; `push_seal.rs` uses the RustCrypto `aes-gcm` crate (a second AEAD stack). The X25519 agreement with the all-zero check is written in `jekt_seal.rs:161` and again inline in `lan_seal.rs:104`.
- Four secret-prefix lists: `common/src/redact.rs:24`, `common/src/secret_shape.rs:18`, `reactive/post_secrets.rs:46` (also covers `glpat-`, `npm_`, `ya29.`, `pypi-`), `audit_activity/scrub.rs:18`. A token shape covered by one is not covered by the others.
- Config writers: `agent_config_render.rs:136` `write_config_file` and `editor_handlers/agent_config.rs:~118` `write_file` are near-identical dispatchers even though a comment says they are shared so they cannot drift; a third CLAUDE.md write is at `startup_refresh.rs:350`. At least four atomic-write copies exist (`settings_file::write_atomic`, `gemini_mcp.rs:125`, `hermes_home.rs:230`, `providers.rs:922`), while `agy_home.rs:77` and `acp_prelaunch.rs` use a plain `fs::write` (a crash mid-write can leave a truncated file).

## 3. Dead code and leftovers

Confirmed by whole-word search (high confidence unless noted). Line counts are approximate.

Whole modules or large blocks with no non-test callers:

| Item | Lines | Evidence |
|---|---|---|
| `srv-core/src/backend/ijson.rs` and `storage/filestore/ijson.rs` | 790 + 124 | module-level `allow(dead_code)`; only caller is the filestore's `append_ijson`, itself called only from `filestore/tests.rs` |
| `backend/userinput.rs` | 382 | its types have no references; `srv/src/server/service/misc.rs:23` answers the call with a stub |
| `backend/base.rs` (live parts excluded) | about 90 of 989 | `migrate_legacy_data_dir:98` (a `~/.waveterm` → `~/.agentmux` copy), `replace_home_dir`, `get_system_summary`, `determine_lang`, `client_arch`, `is_dev_mode`, `get_build_time`, `ensure_mux_config_dir`, `ensure_mux_presets_dir`, `get_domain_socket_name`, `get_mux_app_bin_path` have zero callers |
| `backend/shellexec.rs` (parts) | about 150 | `CommandOpts`, `build_mux_env` (test only), `default_term_size`, `get_written`, `set_read_data`, several constants |
| `backend/service.rs:139` `get_method_meta` | 265 | tests only |
| `registry/migrate.rs:95,257`, `registry/def_migrate.rs:107` | about 315 | one-time migration functions re-exported and run only from tests (`enumerate_objects_dbs` in the same file is live) |
| `srv/src/server/people_editor.rs` | 260 | referenced only by its `mod` line; its own doc says no route exists yet (*scaffolding, medium*) |
| `blockcontroller/app_server_protocol.rs:219-880` | about 280 | 15 per-item allows "Unwired until … Slice N"; the provider is off by default (*planned feature, medium*) |
| `backend/rpc/engine.rs:112-170,347,359,555` | about 95 | stream/handler/auth helpers used only in the file and its tests (*medium*) |
| `srv/src/server/cli_handlers.rs:649` `run_cli_login` | small | returns empty, spawns nothing |
| Smaller: `reactive/types.rs` (4 types), `reactive/poller.rs:95-115`, `layout/place.rs:81,109`, `agent_state.rs:441,489`, `storage/conversation_trust_grants.rs:95,115`, `eventbus.rs:201,209,370`, `storage/store.rs:596,693`, `messaging/slack/*` (3 items), `launcher/src/host_pipe/connection.rs:20-29`, `blockcontroller/mod.rs` (`stop_all_controllers` and constants), unused constants in `mps.rs` and `rpc_types/commands.rs`, `vault/card_target.rs:97`, `vault/card.rs:101`, `lan/gate.rs:82`, `lan/mdns_health.rs:135`, `lan/listeners.rs:334`, `common/src/runtime_mode.rs:166` | about 350 together | zero or test-only callers |

Stale attributes (code is used; the allow or comment is wrong): `srv/src/sagas/sensitive_window.rs:21`, `cef/src/state/{browser_pane,browser_handle,pool,quit}.rs` (12 allows; the comment says "no callers"), `cef/src/input_owner/mod.rs:11-14`, `srv-core/src/registry/mod.rs:18` (doc still says "PR A parallel-write only").

Settings that no longer change anything (defined in `wconfig/types.rs`, the schema and the generated types, read nowhere): `app:dismissarchitecturewarning`, `window:reducedmotion` (the template already says "Deprecated, ignored"), `window:showmenubar`, `window:nativetitlebar`, `window:disablehardwareacceleration`, `window:maxtabcachesize`, `window:savelastwindow`, `preview:showhiddenfiles`, `tab:preset`, `telemetry:enabled` (read only by a test), `cmdtext`, `iconcolor`, `cmd:initscript.sh`, `tab:skipcloseconfirm` (schema and `tab-close-confirm.ts` say "no longer read"), and the connection keys `conn:shellpath`, `conn:ignoresshconfig` and the `ssh:*` auth options (`types.rs:999-1130`, `schema/connections.json`). No setting that is read but never written was found.

Migration leftovers: `migrations/mod.rs:247` still registers `m0002_block_zones_v1`, `m0003_template_sessions_v1`, `m0007_agents_consolidate` (and the helper files `agent_session/migrations/v1_blocks.rs`, `v1_templates.rs`, about 890 lines) although `UPGRADE_FLOOR` is 0.55.0 and `migrations/mod.rs:45` says migrations older than the floor are retired (*origin versions not confirmed, medium*). `storage/migrations.rs:56-183` `LEGACY_TABLE_RENAMES` and `adopt_legacy_table_names` serve pre-flatten databases (*low; depends on the floor*). Serde aliases kept for old payloads: `reactive/types.rs:995,997`, `wconfig/types.rs:769`, `bundle_import.rs:242`, `remote_ops/identity_ops.rs:20`; the `identities.rs:94` alias is deliberate and tested.

Other: no always-on or always-off flag was found; `AGENTMUX_PANE_BACKEND` is constant true off Windows (`cef/src/pane_backend.rs:20-33`, low). Retired providers still appear in comments of `cli_login.rs`. `browser_pane/` and `browser_panes/` in cef have confusable names; the second one's mod doc describes a lifecycle the module no longer has.

## 4. Ranked cleanup list

Effort: S under a day, M a few days, L a week or more. "Test" says how to know it worked.

1. **One login engine and one kill path for sign-in** (M-L). Merge the srv piped/PTY login (`identity_auth_spawn_steps.rs`) and the cef one (`cli_login.rs`) into one launcher that always goes through `make_cli_cmd`, registers the child with the process tracker and cancels with a group/tree kill (`kill_process_group` on Unix, `taskkill /T` on Windows), and also closes the terminal-mode window. Removes: Cancel leaving a login child alive and holding its callback port, a blank sign-in window from an unresolved `.cmd` wrapper, device-code and URL parsing that disagree (2.2, 2.3). Test: a cancel test per harness that starts a fake login CLI which spawns a grandchild and asserts both are gone; a Windows test with a `.cmd` shim.
2. **A single process-tree kill helper** (S-M). Make Unix `kill_pid` and the one-shot CLI paths (ambient, headless, dream, Drone runner) use the group kill with a SIGKILL escalation, give Windows a tree kill for one-shots, and delete `agent_resources::force_kill_tree` and the by-hand variants. Removes: orphaned grandchildren after cancel or stop, a stop that leaves helpers until a pane's job closes (2.2). Test: spawn a shell that forks a sleeper, cancel, assert no survivor on each OS.
3. **One "is signed in" decision per provider** (M). Key everything on the provider id instead of `cli_path.contains("claude")` (`cli_handlers.rs:456`), keep one table of credential files (replacing six), have `capture_cred_baseline` use it, treat a transient probe failure (network, timeout, half-written file, 403 for a feature the account lacks) as unknown, never as signed out, and give `expired`/`needs_reauth`/`invalid` one helper instead of three copies. Removes: a codex binary under a "claude" folder reading as signed out, Copilot-style 403 misreads, accounts stuck in needs-reauth after a misread, renewable accounts skipped as failover targets (2.4). Test: table-driven unit tests with each provider's credential file present, absent, half-written, plus mocked 401/403/timeout results.
4. **One CLI lookup and one spawn factory** (M). Route `spawn_piped_child`, `mcp_probe`, `probe_version_inner` and the Drone runner through `make_cli_cmd`; make `which_candidates`, `tool_store::system_path_of` and the `which` crate calls one function with the extension filter and `.ps1` handling; make `npm_is_available` use `effective_path()`; delete `install_handlers::installed_bin_in`. Removes: shim/no-shim disagreement on Windows, "requires Node.js/npm" after a Node install, native-stub checks applied on one path only (2.1). Test: an inventory test already pins spawn sites (`pane_env.rs` `SPAWN_INVENTORY`); extend it to forbid raw `Command::new` for harnesses, plus Windows `.cmd` fixtures.
5. **One Jekt marker builder and one trust verdict** (M). Replace the `wrap_jekt_message → full → v2_full` chain and its three hand-copied callers with one struct built from the request; compute the WAN verdict once in admission and pass it on; put the freshness windows in one module and give the HTTP review-notice check the relay-accepted-time rule. Removes: held and inbox previews that show a different version, trust or person than the delivery, an echo whose `ESCALATE` contradicts `TRUST`, a late genuine notice marked invalid on one path only (2.6). Test: golden-marker tests comparing the live, held, inbox and echo renderings of the same request.
6. **Run the WAN pull through the same admission as local and LAN** (M-L). Today the WAN path has its own verify, open and replay logic. Removes: a replay or freshness rule fixed on one path only, and the in-memory review-notice guard that resets on restart (2.6). Test: replay and clock-skew vectors against both paths; the existing sealed-body and service vectors.
7. **Merge the held-message stores behind one outbox with one retry policy** (L). Nine places hold or retry messages, two in memory. Removes: lost messages on restart, double retries from two paths. Test: kill srv with messages held in each state and assert redelivery after restart. Do this after item 5, since both touch the marker.
8. **Delete the confirmed dead code** (S, about 3,000 lines): `ijson.rs` pair, `userinput.rs`, the `base.rs` leftovers, `shellexec.rs` leftovers, `get_method_meta`, the one-time registry migrations, `run_cli_login`, the unread settings keys and their schema entries, and the zero-caller helpers in section 3; fix the stale `allow` attributes. Removes: confusing search results and false "supported" signals (for example a documented setting that does nothing). Test: `cargo check --tests` per crate, `gen-rpc-stubs --check`, schema regeneration, and the settings tests. Do not delete the scaffolding items (`people_editor.rs`, `app_server_protocol.rs`) without asking their owners.
9. **One writer for task and card changes** (M; L if the two tables are folded). A single function that writes the row, the history line, the flow note and `WorkQueueChanged`, used by the 20 publishers, the 11 event writers and the four direct card writers. Removes: a card changed by a Drone, incident or vault-expiry path with no history or no UI refresh (2.8). Test: for each former call site, assert one event and one refresh.
10. **Small shared helpers, each S**: one `version_core`/`is_newer`/`is_plain_version` in `common` (deleting about ten copies, and fixing the `+g…` ranking at `one_per_instance.rs:122`); one secret-prefix table for `redact.rs`, `secret_shape.rs`, `post_secrets.rs`, `scrub.rs`; one `fetch_verified` for `update/download.rs` and `cli_download.rs`; one `peers::by_name` for the seven hostname matchers; one `x25519_agree` and one AEAD seal/open for the vault, vault sync, jekt, LAN and cloud seals (and `push_seal` onto ring); one atomic-write helper for the config writers and the two near-identical config dispatchers. Removes: fixes landing in one copy only (a `glpat-` or `ya29.` token refused in a post but left in logs; two hosts with the same name matching differently). Test: a unit test per helper with the cases the old copies disagree on.

Below the top ten: unify the two `rate_limit_event` parsers and tighten the bare-word `usage_limit` rule (S); move Claude, codex, Gemini and Copilot usage windows behind one reader (M); fold the three expiring-post tables into one sweep (S-M); collapse `db_work_cards` into `db_work_queue` (L); pick one archive format and drop `storage/history.rs` if unused (M); delete the legacy `/api/bus/*` handlers after checking external clients (M); retire the pre-floor migrations once the floor is confirmed (S-M).

## 5. What was not confirmed

- Whether the launcher's job object covers one-shot CLIs cancelled on Windows.
- How `agents/runner.rs` resolves `bin`.
- Whether the two pull-request routes into a card (signed notices and the watcher) can conflict.
- Whether the held-inbox path can carry a version 2 message.
- Whether `session_archive.rs` still holds live data and whether `agent_history_*` has any caller outside its handler.
- Origin versions of `m0002`, `m0003` and `m0007`.
- Every "unconfirmed" item above; none was run.
