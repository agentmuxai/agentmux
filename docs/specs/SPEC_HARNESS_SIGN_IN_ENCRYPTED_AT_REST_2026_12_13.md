# SPEC: Every harness's sign-in is sealed at rest (Codex first)

**Status:** proposed — the Codex build is in the PR that adds this file; the other harnesses follow in the rollout order.
**Author:** Tovi@narko (2026-12-13).
**Scope:** the sign-in files AgentMux makes a harness keep in its per-account home: Claude Code, Codex, Gemini, Copilot, Grok, Muse, Antigravity (`agy`), and the DeepSeek harness's Vault key file. Not the model routes (their keys already stay in srv; the harness gets a per-agent gateway token), not the person's own ambient `~/.claude`, `~/.codex`, etc., not container images, and not a per-agent gateway for OAuth plans (option 3 below is a separate future spec).
**Hard rule:** no new prompt of any kind on any platform — no UAC or admin step, no macOS "allow access" prompt for a harness binary, no Linux keyring unlock that can hang a headless host. The design must not add a prompt where there is none today.

## 1. The ask

A harness's sign-in must not sit on disk as readable text. That is every harness AgentMux runs, not only Codex; Codex comes first in the rollout.

## 2. What is true today, from the code

AgentMux creates a per-account home for the OAuth-class harnesses (`provider_class`): Claude Code (`CLAUDE_CONFIG_DIR`), Codex (`CODEX_HOME`), Gemini (`GEMINI_CLI_HOME`), Copilot (`COPILOT_HOME`), Grok (`GROK_HOME`), Muse (`XDG_CONFIG_HOME`), and `agy` (`AGENTMUX_AGY_HOME`, optional account). The harness writes its sign-in there and renews it itself.

| Harness | Sign-in file in the account home | Read by AgentMux today | Who refreshes it, how |
|---|---|---|---|
| Claude Code | `.credentials.json` (`claudeAiOauth.access/refresh/expiresAt`) on Windows and Linux; macOS Keychain item `Claude Code-credentials-<hash of dir>`, never the file | yes (Windows/Linux); macOS answers "unknown" | the CLI, in place (or by replacing the file) |
| Codex | `auth.json` (`tokens.access/id/refresh_token`, `OPENAI_API_KEY`); the CLI's credential-store setting has file, keyring, auto and ephemeral modes, default file | yes | the CLI, in place or by renaming a temp file over it |
| Gemini | the CLI's own file under `GEMINI_CLI_HOME`; AgentMux sets `GEMINI_FORCE_FILE_STORAGE=true` so it does not use an OS store | no (status from the CLI) | the CLI, into the file |
| Copilot | the CLI's own store under `COPILOT_HOME` | no (status from the CLI) | the CLI; layout to verify |
| Grok | `auth.json` (per-scope `key`, `refresh_token`, `expires_at`) | yes | the CLI; `create_time` + 30 days if no expiry |
| Muse | `muse/auth.json` (layout unpublished) | yes (any non-empty value) | the CLI |
| agy | `antigravity-cli/antigravity-oauth-token`; AgentMux sets `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`, else agy uses the OS store | yes (non-empty = signed in) | agy, into the file |
| DeepSeek harness (`dsh`) | `.credentials.yaml`, written by AgentMux from the Vault's DeepSeek key (`dsh_key.rs`), not an OAuth login | AgentMux writes it | AgentMux on launch and on Vault change; dsh reloads it while running |
| Kimi | not in the current harness registry (legacy id); no AgentMux-managed home | — | — |
| Pi, OpenCode, Hermes | not OAuth-class: no account home, no AgentMux login; a route's per-agent gateway token or the person's ambient login | no | the route gateway or the person's own CLI |

- The sign-in files are already watched for refresh writes: `identity/sign_in_watch.rs` follows each account's file through `FsWatchPool` and re-reads it 150 ms after a change; `identity/resolver/sign_in_withhold.rs` keeps the values out of transcripts from that read.
- Container agents get a copy of the account's login under `<AgentMux root>/container-credentials/<container>/<account>/` (`.credentials.json`, `0600`), which is plaintext on the host; on macOS it is read from the Claude Keychain (`container/keychain_credentials.rs`), with write-back for a rotated refresh token.
- The Vault already keeps a key: `backend/vault/seal.rs` seals with ChaCha20-Poly1305, a fresh nonce and the entry id as associated data, and `identity/secret_store.rs` holds that key (see §4.1 for where).

## 3. The options against the code

1. **Each CLI's own keyring option.** Codex supports it; Gemini has one (AgentMux already forces the file); agy has one (AgentMux already forces the file); Claude on macOS uses the Keychain today. As a default it fails the hard rule: a new keychain item for a CLI binary can prompt on macOS ("allow access") and re-prompt after an upgrade, and on Linux it depends on a Secret Service unlock that can hang a headless host. `auto` is worse: it falls back to the plaintext file silently. **Allowed only as a per-platform optimisation where the CLI's store is prompt-free** (e.g. Windows DPAPI/Credential Manager without a consent dialog), and only when it is the same store the CLI already uses; never as the default, and never where the build cannot prove no prompt.
2. **Sealed with the Vault's key, materialized for a run.** A sealed record per account and file, sealed with the key the Vault already keeps (no new prompt on any platform). Before a harness starts, the record is unsealed into the account home (`0600`, atomic replace); the existing sign-in watcher re-seals after every refresh write; the file is removed when the last run of that account ends; a journal and a startup sweep remove or re-seal anything a crash left behind. This is the same shape as two mechanisms already in the tree: the DeepSeek key written from the Vault before launch, and the macOS Claude Keychain read into a staging copy for containers. **Recommended as the shared design.**
3. **A local gateway, so the harness only gets a per-agent token.** Already built for model routes: the harness is pointed at `/api/v1/model/<route>/`, gets a per-agent token held by digest in srv memory for that launch, and the real key never leaves srv (`backend/model_gateway/token.rs`, `launch.rs`). It is the strongest end state — nothing to seal at rest because the harness never holds the real login — but each OAuth plan's protocol (ChatGPT backend, Anthropic, Gemini, Copilot) is its own fronting job. **A separate future spec, not this build.**

## 4. Design (option 2, shared)

1. **A sealed sign-in store.** One sealed record per `(provider, account id, file role)` in AgentMux's own store, sealed with the Vault's key and associated data naming the provider, account and file; never a person-visible Vault entry.
2. **Where the Vault's key is held, and why it needs no keyring prompt.**
   - **Desktop (macOS, Windows, Linux with a session):** the existing srv keychain item, read through `keychain_without_dialogs`; an item that needs consent returns a status instead of showing a dialog, so the launch reports "needs consent" and never prompts. This is existing srv behaviour, unchanged.
   - **Headless Linux (bookee, charlie-type hosts, the headless instance):** srv's file store, one `0600` file per entry in a `0700` directory; where `systemd-creds` is usable, the store seals each entry with it. No keyring, no Secret Service, no unlock, no prompt. **Gap:** without `systemd-creds`, the key file is plaintext beside the sealed records, protected by file permissions only — a stolen disk with srv's data directory defeats the seal, exactly as the Vault's own entries are exposed on such a host today. That is a stated gap, not a prompt.
   - **Containers:** a container agent never reads the Vault or the store; the host's srv holds the key and materializes the credential into the container's mount/staging folder. Nothing in the container depends on a keyring.
3. **Materialize for a run.** At launch, the record is unsealed into the account's home at the harness's own path with `0600` and an atomic replace; a per-account lock and a run count mean two agents on one account share the one file and the last exit removes it. A file the harness wrote itself, with no record yet (an existing account), is migrated by sealing it and removing the plaintext in the same step, then materializing it again for the next run.
4. **Re-seal on refresh.** The existing sign-in watcher (`FsWatchPool`, 150 ms settle) is extended: after each write it seals the new file over the record. A write that is unreadable or still in pieces is retried on the next event; the file is never truncated by AgentMux while the harness holds it. The transcript withholding keeps working from the same read while the file is materialized.
5. **Exit and crash.** The last run deletes the materialized file after a final seal. A journal entry is written before materialization and cleared after the delete; at srv start, every journal entry whose file exists is sealed (if it is newer) and deleted, so a crash, `kill -9` or power loss leaves plaintext only until the next start, never permanently.
6. **Sign-in and sign-out.** A login runs with the file materialized (an absent file means "signed out" to the CLI); the watcher seals the login as it is written, and the file is removed after. Sign-out and account deletion delete both the materialized file and the sealed record; the existing cleanup that removes a login file (`identity/cleanup.rs`) is extended to the record.
7. **Status without trusting plaintext.** The probes stay as they are for the file-based harnesses while the file is materialized; when it is not materialized, AgentMux asks the harness (status command/app-server `account/read`) or uses the sealed record's expiry, never a plaintext file. `Unknown` keeps its meaning.
8. **Container staging.** The staged copy under `container-credentials/` becomes a sealed record too: unsealed into the staging folder only while the container runs and re-sealed on refresh; on macOS the Keychain stays the authority and the staged copy is read/written exactly as today, but no plaintext copy is left on the host when the container is not running.
9. **No new prompts, checked.** The build asserts that no path it adds calls the OS credential store (beyond the existing Vault key read), a UAC/consent API, or starts a keyring/Secret Service dependency. A macOS keychain that needs consent surfaces as a status, not a dialog.

## 5. Per-harness treatment, refresh behaviour and race risk

| Harness | Treatment | Refresh / rewrite | Refresh race |
|---|---|---|---|
| Codex (first) | force `cli_auth_credentials_store = "file"` in the account's `config.toml` (never `keyring`/`auto`, so no prompt), seal `auth.json` | CLI rewrites `auth.json` on refresh; may write in place or replace via rename | two CLIs on one account can rotate the refresh token under each other (existing); the shared file + lock is unchanged |
| Claude Code | seal `.credentials.json` on Windows/Linux; macOS Keychain left as-is (already encrypted, no prompt) | CLI refreshes in place or replaces the file; macOS writes the Keychain item | same shared-file hazard; the macOS Keychain write-back (container) already has an expiry comparison |
| Gemini | keep `GEMINI_FORCE_FILE_STORAGE=true`, seal its file | CLI refreshes into its file; exact path/rewrite confirmed in the build | shared-file hazard; if the CLI rewrites config too, only the credential file is watched |
| Copilot | verify the store under `COPILOT_HOME`; seal it if it is a file | CLI refreshes into its store; layout unknown | shared-store hazard; if it is an OS store with no prompt-free file, it is the one harness where option 2 may not meet "never plaintext" without the gateway — flagged, not forced |
| Grok | seal `auth.json` | CLI refreshes into the file; 30-day fallback when no expiry | shared-file hazard; the watcher already reads it |
| Muse | seal `muse/auth.json` | CLI refreshes; layout unpublished | shared-file hazard; sealed/restored opaquely |
| agy | already force-file; seal the token file | agy renews into the file | shared-file hazard; no OS store access added |
| DeepSeek (`dsh`) | seal `.credentials.yaml` that AgentMux writes from the Vault key; materialize only while a dsh agent runs | AgentMux writes on launch/Vault change; dsh reloads it while running | AgentMux and dsh can both write; the watcher seals the latest complete write; one key serves every dsh agent |
| Kimi | not in the current registry (legacy id); no AgentMux-managed login | — | nothing to seal; if the harness returns, it uses this design |
| Pi, OpenCode, Hermes | no AgentMux-managed login: a route's gateway token (in the spawn environment, not in a persisted config file) or the person's ambient login | the route gateway or their own CLI | a route token is per-launch and route-scoped; ambient logins are not AgentMux's |

## 6. Rollout order

1. Codex (one PR): the sealed store, materialize/re-seal/remove, the journal and crash sweep, the `config.toml` file-mode setting, the `/btw` `-c` override, the status probe, tests.
2. Claude Code's file-mode path and the container staging seal.
3. Gemini, Grok, Muse, agy (one harness per PR if their paths differ).
4. Copilot's file verification and, if needed, its gateway follow-up.
5. DeepSeek's `.credentials.yaml`.

Option 1 may be applied later as a per-platform optimisation only where a CLI's own store is proven prompt-free (e.g. Windows DPAPI), as a replacement for materializing that one file, never as the default.

## 7. Guarantees

- No AgentMux-managed harness sign-in is readable at rest: only the sealed record exists outside a run; the plaintext file exists only while an agent of that account runs.
- No new prompt on any platform: no UAC/admin, no macOS keychain consent dialog for a harness binary, no Linux keyring unlock. On headless Linux the Vault key is the file store (or `systemd-creds`), not a keyring; containers reach the credential only through the host.
- **On a headless host the protection equals the Vault's own:** the key is a file readable only by that user, so it guards against other users and copied files, not a stolen disk (where `systemd-creds` is usable, the stored key is sealed by it). This is stated as a limit, not a prompt: the design adds no dialog to improve on it.
- A crash leaves plaintext only until the next srv start; the sweep re-seals it and deletes it.
- A refresh the harness writes is sealed within the watcher's settle (150 ms); a two-agent account shares one file and one lock, as today.
- Signing out or deleting the account removes both the file and the record.
- Container staging leaves no plaintext on the host while the container is not running.

## 8. Secrets outside the Vault

The sign-ins in this spec are sealed with the Vault's key, not moved into the Vault. Which other secrets AgentMux keeps outside the Vault, and what moving each into the Vault would take, is its own research task (#50051) and its report is private because it maps where secrets live. This spec guarantees only what §7 states, for the harness sign-ins; it makes no claim about other secrets.

## 9. Acceptance and tests

- **Seal/restore**: a sealed record materializes byte-for-byte, with `0600`, at the harness's path; the record contains no plaintext in the store or its journal; a wrong associated data (another account/provider) cannot open it.
- **Refresh**: a write to the materialized file (in place and temp-file-rename) is sealed within the settle; an unreadable mid-write file is retried, not sealed; the withholding still reads it.
- **Exit and crash**: the last-run exit removes the file; a simulated crash (journal entry + file) is sealed and removed at the next start; two runs of one account share the file and only the last removes it.
- **Migration**: an existing plaintext login is sealed once, then materialized for the next run, with no permanent window in which both a record and a plaintext file exist.
- **No prompts**: the store is reached only through the Vault key path; a missing/consent-needed keychain yields a status, not a dialog; no new process, no keyring call; headless file-store and `systemd-creds` paths do not touch a keyring.
- **Per harness**: Codex `config.toml` says `file`, `/btw` argv carries the override, app-server status is used when the file is absent; Gemini/agy force-file variables stay; the others' materialize/re-seal tests.
- **Containers**: the staging folder holds a sealed record when the container is stopped; it is materialized only while the container runs; macOS staging still uses the Keychain entry.
- **e2e on macOS, Windows and Linux**: sign in, run, let a refresh happen, restart, crash-kill; at every point outside a run the account home has no readable sign-in; sign out clears the record.

## 10. Out of scope

- Model routes: their key never leaves srv and the harness gets a per-agent gateway token; that design is unchanged.
- Option 3 (a gateway for the OAuth plans' own protocols): a separate future spec.
- The person's ambient `~/.claude`, `~/.codex`, `~/.gemini`, etc.; AgentMux only manages the homes it creates.
- Container images' own homes; and new harnesses that are not OAuth-class (when one gains an account, it uses this design).
