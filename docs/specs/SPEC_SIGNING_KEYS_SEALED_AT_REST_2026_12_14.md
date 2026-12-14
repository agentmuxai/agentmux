# SPEC: The machine's signing keys are sealed at rest

**Status:** active — implemented in the signing-keys change (`#50052` item 2).
**Author:** Tovi@narko (2026-12-14).
**Scope:** the private signing keys srv keeps on this machine: the per-agent LAN keypairs
(`db_agent_lan_keys`, `db_agent_lan_keys_by_uid`), the jekt HMAC keys (`db_agent_jekt_keys`), the
legacy WAN keypairs (`db_agent_wan_keys`, `db_agent_wan_keys_by_uid`), the host's LAN key table
(`db_host_lan_keys`, in the identity store) and the WAN identity store's install and agent keys
(`wan.db`). Not the agent identity tokens (`SPEC_AGENT_IDENTITY_TOKEN_SEALED_AT_REST_2026_12_13.md`)
and not the harness sign-ins (`SPEC_HARNESS_SIGN_IN_ENCRYPTED_AT_REST_2026_12_13.md`).
**Hard rule:** no new prompt of any kind on any platform. The keys are sealed with the Vault key the
build already keeps.

## 1. The ask

Every signing private key AgentMux keeps must not sit on disk as readable text. These keys are what
make a jekt provably come from this agent, and LAN peers pin them permanently. Losing them is losing
the machine's identity; leaking them is a forged signature from that agent.

## 2. What was true, from the code

`srv` mints one Ed25519 keypair per agent for the LAN tier (`agent_lan_keys.rs`, and the UID-keyed
copy in `agent_uid_keys.rs`), one HMAC key per agent for the host tier (`agent_jekt_keys.rs`, rotated
after 24 h), one Ed25519 keypair per agent for the WAN tier (legacy `agent_wan_keys.rs`, imported once
into `wan.db`), and one install keypair in `wan.db` (`wan_identity.rs`). The host's copy of the LAN
key, shared by every channel, is in `db_host_lan_keys` (`host_lan_keys.rs`). Each private half was a
base64 seed in a plaintext SQLite column. The Vault already keeps one 256-bit key and seals with
ChaCha20-Poly1305, a fresh nonce and associated data (`backend/vault/seal.rs`).

## 3. Design

1. **Sealed columns, not Vault entries.** Each table gains a `sealed BLOB` column through the
   additive-column step, so no schema-version bump. Once a row is sealed, a build older than this one
   reads `private_key` as empty (and can overwrite the host pair with its own), so a downgrade must not
   run beside or after the sealing build; before that, the older build reads the plaintext rows a failed
   seal leaves behind. An entry would drag in versions, history, sync, shares, merge and export; these
   keys must never touch any of them.
2. **Bound to the row.** Each value is sealed with the Vault key and associated data naming the table
   and the row (`lan:<agent_id>`, `lan-uid:<uid>`, `jekt:<agent_id>`, `wan-legacy:<agent_id>`,
   `wan-uid:<uid>`, `wan-agent:<agent_id>`, `wan-instance:1`, `host-lan:<kind>:<subject>`), so a
   sealed value copied to another row does not open.
3. **Mint, rotate and adopt write the sealed column only, and never plaintext.** A mint resolves the
   Vault key itself: the key already read this process, else the stored key, else — when no key exists
   at all — one made under the Vault's own rule (the Vault has no entries and no sealed data exists),
   with the identity store attached at boot so a mint can check the Vault is empty. If the key can be
   neither read nor made (for example a damaged key, or the key missing while the Vault has entries)
   the mint is an error; it is never written in the clear. The same holds for a minted or rotated agent
   identity token (`agent_tokens.rs`). A non-empty plaintext column wins over a sealed value on read:
   only a later write (an older build running beside this one) leaves one, and the boot pass re-seals
   it over the stale sealed value.
4. **Boot pass, before anything signs.** `Store::seal_signing_keys` runs once in
   `open_stores_and_migrate` (`bootstrap/store_attach.rs::seal_and_attach_token_index`), which is
   before agents spawn, before `bind_listeners_and_network` and therefore before LAN discovery, the
   LAN listeners and the WAN relay. It seals every plaintext row, opens each sealed value back and
   compares it to the value it replaces before clearing the plaintext, then rewrites the database with
   `secure_delete` on (`VACUUM` and a truncating WAL checkpoint). A marker row per database records the
   rewrite; one that could not run is retried at the next start. The key is made only while the Vault
   has no entries, only to seal a plaintext row, and only where that cannot wait on a person at
   startup (the same rule as the tokens).
5. **Fail-closed, never re-minted.** After sealing there is no plaintext to fall back to. A sealed row
   that does not open is an error, never "no key": every `load`/`ensure` refuses, and a rotate is
   refused too. A new LAN or WAN identity is a person-initiated reset with its own words (a new
   install or a new keypair is a different machine to every peer and drops every pin), never a silent
   re-mint. `Store::verify_signing_keys` opens every sealed row once at the end of the pass and records
   the refusal, so all signing reads fail with the same reason.
6. **No new Vault key over sealed keys.** `note_sealed_agent_data()` counts the sealed signing rows
   (object store, host table, `wan.db`) beside the sealed tokens and environments. `seal::key(true)`
   refuses to create a key while `sealed_data_exists()` is set, which covers the Vault's own create
   paths (`vault/mod.rs`, `capture.rs`). A read that finds a sealed row also sets that flag, so a
   `wan.db` that failed to attach before the boot pass still cannot lead to a new key.
7. **The status names the person's fix.** A refusal says to restore the Vault key from the keychain
   (on a headless host, from the backup of the same build), not to "approve" anything: there is no
   consent prompt here. `GET /agentmux/agents/self/keys` carries the same line in an `unavailable`
   field, and the boot log names it.

## 4. What is lost, and the backup

These keys cannot be re-derived. If the Vault key is lost, the LAN and WAN identity and its pins are
lost with it; agent identity tokens only re-mint. This change has **no backup UI**: a key backup (or
the Vault's export) and the person-initiated identity reset are separate tasks, filed from this one.
Until the backup ships, the release docs state plainly that the Vault key is what keeps these keys
readable. The key is made at the first mint when it does not exist yet and the Vault is empty (the
same rule as the Vault's own first write), so a fresh install's first agent gets a sealed key on every
platform; where the key cannot be read or made, the mint is an error rather than a plaintext key.

## 5. Limits

A backup, a copy of the data directory, WAL/SHM, a crash dump or a **build older than this one** taken
or run **before** the migration can still hold or read the old plaintext; the pass rewrites the live
files, not copies. After a row is sealed, a build older than this one must not run: it reads the
private key as empty (and, for the host table, can overwrite the pair). The release notes say so. The
Vault key itself stays in the OS keychain, or the headless file store, whose protection is the file's
permissions (`SPEC_VAULT_KEY_ON_HEADLESS_HOSTS_2026_12_13.md`, item 9).

## 6. Tests

`crates/srv-core/src/backend/storage/signing_key_seal.rs` (seal, verify-then-clear, no-key path, AAD
binding, the rewrite marker, `sealed_signing_key_count`); per store a sealed round-trip and a
"cannot open, is not re-minted" case (`agent_lan_keys.rs`, `agent_jekt_keys.rs`,
`host_lan_keys/tests.rs`, `wan_identity.rs`); the boot order and the status line are read by
`store_attach.rs` and `agent_self_keys.rs`.

## 7. Docs

The user-facing credential-storage page states, per release, that the machine's signing keys are
sealed and what losing the Vault key costs. The docs change ships in the release that carries this
code (hold label), never before it.
