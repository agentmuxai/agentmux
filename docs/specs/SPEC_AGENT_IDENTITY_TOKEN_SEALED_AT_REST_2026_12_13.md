# SPEC: An agent's identity token is sealed at rest

**Status:** active — the agent identity token is sealed in `db_agent_tokens` in PR #10023.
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
4. **Boot pass, only when there is something to do.** [`Store::seal_agent_tokens`] runs only when the
   table holds a token at all: an install where no agent has spawned never reads the OS secret
   store. When it runs, every row whose plaintext column is non-empty is sealed, opened back and
   compared before the plaintext is cleared; a row it cannot seal stays exactly as it was (nothing
   is lost). Only then is the token index attached, so no row is left plaintext behind an attached
   index. A token minted on a start that had no key stays plaintext until the next start that can
   seal it.
5. **The key is made only while the Vault is empty, and only to seal a token.** If no Vault key
   exists and the Vault has no entries and there is a plaintext row to seal, one is made (the same
   rule every other seal caller follows); if the Vault has entries (a new key could not open them),
   or the count cannot be read, no key is made, a warning is logged, and the tokens stay plaintext.
   A start that holds only sealed rows reads the key to open them; it never makes one. Making the
   key must never wait on a person at startup: the file store is a file write, and the Windows and
   macOS OS stores create a new item without asking, but a Linux Secret Service can be locked and
   block the write on an unlock prompt. There the key is left to a Vault operation, and the tokens
   are sealed at the next start after it exists.
6. **The plaintext does not survive in the file.** The pass turns `secure_delete` on, clears the
   plaintext cells, then runs `VACUUM` and `PRAGMA wal_checkpoint(TRUNCATE)`, so the free pages and
   WAL frames that held the value are overwritten; the previous `secure_delete` setting is put back
   afterwards, so deletes elsewhere pay nothing for it. A row in `db_agent_token_seal` records that
   the rewrite finished. If it could not run (a full disk, an I/O error) the row stays unset and
   every later start retries the rewrite, even though no plaintext is left to seal.
7. **Reads unseal.** The boot index and `agent_token_load` open the sealed value with the key the
   boot pass read. A sealed row that cannot be opened is logged and left out of the index (that
   agent is unattributed, which is fail-open by design), never treated as a refusal.
8. **No value in a log or a transcript.** The token is registered with the transcript withholding
   registry when it is minted, loaded or indexed, before this change and after it.

## 4. What this does not protect

- A process running as the person can read the Vault key and the database, exactly as it can reach
  the Vault; that limit is stated on the security page.
- While a row is one the migration could not seal (the key was unavailable), the token is plaintext
  until the next start that can seal it. On Linux with a keychain and no Vault key yet, that is the
  first start after a Vault operation makes the key: making it at startup could block on a keyring
  unlock prompt.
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
- the rewrite is recorded, the previous `secure_delete` setting is put back, and a rewrite that did
  not run is retried at the next start (with the key and without it);
- a Vault key may be made only while the Vault is empty: an entry, or an unreadable count, forbids it;
- a store with no token does nothing at all.
