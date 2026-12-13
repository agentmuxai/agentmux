# SPEC: An agent's identity token is sealed at rest

**Status:** active — the agent identity token (`AGENTMUX_AGENT_TOKEN`) is sealed in the channel's
`objects.db` in the PR this spec ships with.
**Author:** Tovi@narko (2026-12-13).
**Scope:** the per-agent local identity token in `db_agent_tokens` (`crates/srv-core/src/backend/storage/agent_tokens.rs`).
Not the harness sign-ins (`SPEC_HARNESS_SIGN_IN_ENCRYPTED_AT_REST_2026_12_13.md`), not the agents'
LAN/WAN/jekt signing keys, which follow in their own changes.
**Hard rule:** no new prompt of any kind on any platform. The token is sealed with the Vault key the
build already keeps; no OS keychain item, UAC step or keyring unlock is added.

## 1. The ask

An agent's identity token is a secret: only the server and the agent it spawned hold it, and a later
phase uses it to attribute a request to the agent's UID. It must not sit on disk as readable text,
the same way no Vault entry does.

## 2. What is true today, from the code

`db_agent_tokens` (v37, `migrations/object_schema.rs`) holds `agent_id` (the agent's UID),
`token` (the plaintext value) and `created_at`, in the channel's `objects.db`. The token is minted
at spawn (`agent_token_ensure`), replaced on request (`agent_token_rotate`), revoked with the agent
(`purge_agent_dependents`), and read at boot into an in-memory `TokenIndex` so attributing a request
never reads the store. The Vault already keeps a 256-bit key and seals with ChaCha20-Poly1305, a
fresh nonce and associated data (`backend/vault/seal.rs`).

## 3. Design

1. **A sealed column.** `db_agent_tokens.sealed` (BLOB, empty by default) is added with the
   existing additive-column step, so no schema-version bump: an older build ignores it and reads
   the plaintext rows a failed seal leaves behind.
2. **Sealed at the row, bound to the row.** The value is sealed with the Vault key and associated
   data `agent-token:<agent_id>`, so a sealed token copied to another agent's row does not open.
3. **Mint and rotate write the sealed column only.** `token` is written `''`. A mint reads the key
   only if the process has already read it (`seal::cached`), so a spawn never asks the OS for
   anything; the boot pass is what makes it available.
4. **Boot migration, once.** After the identity store opens, [`Store::seal_agent_tokens`] seals every
   row whose plaintext column is non-empty, opens each value back and compares it before clearing
   the plaintext. A row it cannot seal stays exactly as it was (nothing is lost). Only then is the
   token index attached, so no row is left plaintext behind an attached index.
5. **The key is made only while the Vault is empty.** If no Vault key exists and the Vault has no
   entries, one is made (the same rule every other seal caller follows); if the Vault has entries
   and the key is missing, no key is made — that key could not open the entries — a warning is
   logged, and the tokens stay plaintext. A Vault count that cannot be read is not a licence to
   make a key.
6. **The plaintext does not survive in the file.** After a pass that sealed rows: `PRAGMA
   secure_delete=ON`, then `VACUUM`, then `PRAGMA wal_checkpoint(TRUNCATE)`, so the cleared cells,
   free pages and WAL frames that held the value are overwritten. If the compaction itself fails (a
   full disk, an I/O error), the rows are still sealed and every later start truncates the WAL, so
   the frame that wrote the plaintext goes with the first truncate that succeeds.
7. **Reads unseal.** The boot index and `agent_token_load` open the sealed value with the key the
   boot pass read. A sealed row that cannot be opened is logged and left out of the index (that
   agent is unattributed, which is fail-open by design), never treated as a refusal.
8. **No value in a log or a transcript.** The token is registered with the transcript withholding
   registry when it is minted, loaded or indexed, before this change and after it.

## 4. What this does not protect

- A process running as the person can read the Vault key and the database, exactly as it can reach
  the Vault; that limit is stated on the security page.
- While a row is one the migration could not seal (the key was unavailable), the token is plaintext
  until the next start that can seal it.
- The OS, a backup, or the disk's own free space may still hold a copy written before this change;
  the migration removes the database's copy, not every historical one.
- A token held in an agent's process environment is readable by that process and by anything it
  runs, by design (`AGENTMUX_AGENT_TOKEN` is handed to the agent).

## 5. Tests

`crates/srv-core/src/backend/storage/agent_tokens.rs`:

- the migration seals every plaintext row, clears the column, the sealed bytes do not contain the
  token, load/index/ensure agree, and a second pass does nothing;
- with no key, every row is left exactly as it was and stays readable;
- a mint and a rotate write the sealed column only, load opens it, and a rotated token survives an
  index rebuild while the old one stops working;
- a sealed token moved to another agent's row does not open and is not attributed;
- a Vault key may be made only while the Vault is empty: an entry, or an unreadable count, forbids it.
