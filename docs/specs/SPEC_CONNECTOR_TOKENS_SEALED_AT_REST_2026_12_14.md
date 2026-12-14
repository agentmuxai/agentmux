# SPEC: Connector OAuth tokens are sealed at rest with the Vault key

**Status:** active — implemented in the connector-tokens change (#50052 item 3). Wren's Vault-side
design check answered (store, sealed access token, SavedClient, boot order, three additions).
**Author:** Tovi@narko (2026-12-14).
**Scope:** the service-OAuth token blob of a connector account (Google, Microsoft, GitHub,
Slack), the per-account BYO client secret that rides in it, and the provider-level saved BYO client
(`oauth_tokens::SavedClient`). Not the MuxBus / AgentMux Cloud sign-in and not the harness sign-ins
(#50049/#50050).
**Task:** #50052 item 3.
**Hard rule:** no new prompt of any kind on any platform. The Vault key the build already keeps is
the one key.

## 1. The ask

The audit (#50051, §2.2) found the largest remaining class of provider credentials outside the
Vault: one `secret_store` blob per connector account, `{access_token, refresh_token, expires_at,
client_secret}` as JSON, read and rewritten by srv on every connector use and refresh, plus one
provider-level saved client (`oauth-client:<provider>`). The operator wrote that item 3 "should all
be in the vault"; Wren's Vault-side answer is that machine secrets go in a **sealed column**, not a
Vault entry, because an entry drags in versions, history, sync, shares, merge and export. She also
said: never sync them.

## 2. What was true, from the code

- `crates/srv-core/src/identity/oauth_tokens.rs`: `TokenBlob` is the JSON above; `KeychainSecrets`
  read and wrote it through `identity/secret_store` under the account id. `access_token_for` read
  it, refreshed within 60 s of expiry, and wrote the new blob back. `bearer_value` pulled
  `access_token` out for a launch/agent environment. `SavedClient` is a separate entry keyed by
  provider (`oauth-client:<provider>`).
- `identity/oauth_client.rs::complete` wrote the first blob after a connect; the brokered GitHub
  path refreshes through `github_connect::refresh_blob` and the broker store.
- `identity/resolver/secret.rs` refreshed best-effort before a launch, then `resolve_stored` read
  the blob again and took `bearer_value`.
- `revoke_before_delete` read the blob before deleting the account.
- The callers were `oauth_client::complete`, `oauth_tokens::access_token_for`,
  `resolver/secret.rs`, `app_api/identity.rs`, `google_handlers`, `github_connect`,
  `github_tokens`, `github_installs` and `agent_handlers/identity_delete.rs`. Some had the identity
  store in hand; some did not.

## 3. Design

1. **A sealed row, not an entry.** A new table in `shared/identity-store.db` (the store that holds
   the Vault), added with `CREATE TABLE IF NOT EXISTS` (no schema-version bump, so an older build
   keeps opening the file):

   ```sql
   CREATE TABLE IF NOT EXISTS db_connector_tokens (
       account_id TEXT PRIMARY KEY,
       sealed     BLOB NOT NULL,
       updated_at INTEGER NOT NULL
   );
   ```

   Each row is sealed with the Vault key, ChaCha20-Poly1305, associated data naming what it belongs
   to: an account's token blob uses `connector-token-v1:<account_id>` under the row id
   `<account_id>`; a provider's saved client uses `connector-client-v1:<provider>` under the row id
   `client:<provider>`. A row copied elsewhere does not open. The table is in no sync collection:
   these secrets never leave the machine.
2. **The whole blob is sealed, access token included** (Wren's answer). Two srv processes (stable
   plus a dev channel or two versions) share the row; with rotating refresh tokens a refresh at
   every start races and the loser's refresh token is dead, so a sealed access token with
   `expires_at` gives about one refresh an hour per account. A provider answer with no refresh token
   (a GitHub OAuth app token) has only the access token as its credential.
3. **One store handle, the `attach_store` pattern.** A `ConnectorTokens` unit struct owns the global
   `Arc<Store>` (`github_tokens::attach_store` is the existing pattern), attached in
   `bootstrap/stores.rs` before anything can read a token. `TokenSecrets` gains `put_for_refresh` (a
   default calling `put`), so the callers change one type name.
4. **Migration on read, and a boot pass where the store may be read at boot.** A row does not exist
   for an account yet: read the `secret_store` entry, seal it into the row, read it back (the same
   `opens_with_key` check the signing-key pass uses), and only then delete the OS entry. The write is
   insert-if-absent (`connector_token_insert`), so two concurrent first reads (or a boot pass in
   another srv process) cannot let the slower writer overwrite a newer pair the other wrote; the
   loser reads the sealed row and answers with it. The boot pass walks every OAuth account (the
   account list is read from the primary `id_store`, whose mirror in the identity store is not
   guaranteed complete) and the four providers' saved clients, so a secret nobody reads still moves;
   the saved-client migration is insert-if-absent too. It runs only where `may_run_boot_pass()` says
   (`may_make_key_at_boot_for`'s shape): always for the file store, release only on macOS, never on
   Linux with the Secret Service (a locked service can block on an unlock prompt); there it is
   migrate-on-read only. The store is attached (and the pass runs) only when the identity store is
   the real one: when `open_identity_store` falls back to the per-channel `mstore`, there is no
   `db_connector_tokens` table and the OS path stays in use. A store without the table also reads as
   "no sealed row" rather than an error, so a degraded start keeps working. The Vault key is
   requested through `boot_key`, with the pending OS entries counted as plaintext rows, so a
   tokens-only machine gets the key under the same rule (Vault empty, platform allowed). Per-account
   failure leaves that OS entry untouched and does not stop the pass.
5. **A sealed row wins over an OS entry beside it.** After the migration an OS entry is only
   left behind by a delete that failed (or written by an older build running beside this one). The
   sealed row is the authority: a read of an account with a sealed row removes the OS entry (best
   effort; the next read or the boot pass retries), and the boot pass removes a leftover OS entry
   beside a sealed row that opens. A sealed row that does not open is fail-closed: the read is an
   error and the OS entry is left untouched (never deleted, never used to overwrite the row). An OS
   entry with no sealed row at all is the only migration source.
6. **A rotated refresh token is never lost.** When a refresh rotates the refresh token, the new pair
   is sealed and read back before the new access token is used (`access_token_for` puts before it
   returns through `put_for_refresh`). The OS store is a fallback only for an account with no sealed
   row at all: a sealed-save database error (busy, full) or a failed seal while a sealed row exists
   keeps the new pair in the pending map instead of writing the OS store under a row the read prefers
   (a stale sealed row must never shadow the new pair). If neither store takes the pair (no key and
   the OS write fails), the pair is kept in a process-global pending map (`Zeroizing`), its access
   token is used, the write is retried on the next read (a pending pair is newer than both stores and
   is checked first), and a warning is logged; it never falls back to the previous refresh token. The
   retry from the pending map tries the sealed store first and, when no sealed row exists and no Vault
   key is readable, retries the OS store too (a transient OS failure on a key-deferred platform such
   as Linux Secret Service must not keep the pair memory-only forever). Token writes (a strict save, a
   refresh save and a pending retry) are serialized by one process-wide write lock, and a pending
   retry re-reads the pending map under it before writing: a delayed retry of an older pair can never
   overwrite a newer pair a refresh saved meanwhile, and a request that waited reads the newest pair.
   The
   connect flow's first write uses the strict `put`: when only memory took the pair it reports the
   failure instead of a connected account that would be lost at restart. A saved BYO client follows
   the same rule: a failed sealed save with a sealed client row present is an error, never an OS
   write under the stale row. The new secrets are registered with `withhold` before any persistence
   attempt, so a token returned right after a refresh is withheld too.
7. **A launch refresh is best effort, as before.** `resolve_account_secret` takes the token from
   `access_token_for` (the sealed row is the only read). A refresh that fails for a reason other than
   a refused grant (offline, a provider outage) logs and the stored access token is used; a grant the
   provider refuses (reconnect-needed) is an error. Nothing reads the blob a second time.
8. **Fail-closed.** A sealed row that does not open is an error, never "no token": the account reads
   as needing to be connected again, with the restore-the-Vault-key line. `seal::key(true)` must
   refuse while a sealed connector row exists: `seal_and_attach_token_index` counts them with
   `seal::note_sealed_data()` before any pass can make a key.
9. **Transcript withholding.** A value read out of a sealed row is registered with
   `transcript::withhold`, as the keychain reads were; the token blob's access token, refresh token
   and client secret (and a saved client's secret) are registered individually too, so a transcript
   holding just one of them is withheld.
10. **Deletion removes the row.** Account deletion (`cleanup_account_secrets`, the API's
   `delete_secret`), the revoke flow and the cleanup path remove the sealed row independently of the
   OS delete (a failed OS delete never leaves the sealed row behind); no orphan keeps a secret.

## 4. What changed

- `backend/storage/connector_tokens.rs` (new): the table, seal/open, token and client rows,
  load/save/delete, insert-if-absent for the migration (`connector_token_insert`,
  `connector_client_insert`), `connector_token_exists` (for the fallback rule), a missing table
  treated as "no sealed row", the count, and its tests.
- `backend/storage/migrations.rs`: the table in `run_identity_store_schema`.
- `backend/storage/seal_boot.rs` + `storage/mod.rs`: `boot_key` and `may_run_boot_pass` shared.
- `srv/bootstrap/store_attach.rs`: a sealed connector secret sets `seal::note_sealed_data()` before
  the signing-key pass.
- `srv/bootstrap/stores.rs`: attach the identity store, run the boot migration.
- `identity/oauth_tokens.rs`: `ConnectorTokens` (sealed row wins, pending retry first, OS write
  fallback, strict `put` vs `put_for_refresh`), `save_token` and its outcome, token-level
  withholding, the sealed client functions, `delete_sealed_connector_token`, the boot migration, and
  the revoke delete.
- `identity/resolver/secret.rs`: an OAuth account's value comes from `access_token_for` (which reads
  the sealed row), not from a second read of the blob; a failed refresh that is not a reconnect falls
  back to the stored access token, as the old launch path did.
- `identity/cleanup.rs`, `srv/server/app_api/identity.rs`: an account's deletion removes the sealed
  row beside its old OS entry, independently of whether the OS delete succeeds. When a new account's
  connect cannot be persisted (`oauth_client.rs`), its rollback removes the sealed row and pending
  pair as well as the OS entry, so no orphan token is kept under an account UUID that was never made.
- `identity/oauth_tokens_tests.rs`: the ordering test (OS entry only → sealed + OS entry removed;
  stale OS entry beside a sealed row → sealed wins, OS removed; pending pair → used and saved, OS
  removed; unopenable sealed row + OS entry → error, OS entry untouched; access/refresh tokens
  withheld individually).
- `google_handlers`, `oauth_client`, `github_tokens`, `github_installs`, `identity_delete`: the one
  type name.

## 5. What breaks, and the limits

- An older build (or a rollback) reads only the OS entry. Once the pass deletes it, that build shows
  the account as not connected and the person re-connects. The OS entry is not kept to avoid it:
  that would defeat the point. And an older build running beside this one that writes the OS entry
  after a sealed row exists is ignored: the sealed row wins and the OS entry is removed on the first
  read (the older build's refreshed token is not used here; connect the account again in this build
  to have one pair again).
- The OS entry is deleted only after the sealed row reads back. A copy of the secret store, a keychain
  backup or a crash dump made before the pass can still hold the old blob; srv rewrites only what it
  writes.

## 6. Tests

- `connector_tokens.rs`: seal/open round trip (the sealed bytes hold no plaintext), the AAD bound to
  the row (a row moved to another account, or a token row under a client row, does not open), the
  client row, delete, the count.
- `resolver::secret`, `oauth_tokens`, `oauth_client` and `cleanup` suites pass with the new seam.
- The boot migration, the OS-wins and pending rules are reviewed by reading; a unit test needs a
  process-global store and a file `secret_store`, which the suite cannot give twice.

## 7. Docs

`agentmuxai/agentmux-docs` `src/content/docs/security/identity-credential-storage.md`: the connectors
paragraph and the credential table say the token blobs and saved clients are sealed in
`shared/identity-store.db`. Held for the release that carries the code.
