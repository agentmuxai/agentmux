# SPEC: Connector OAuth tokens are sealed at rest with the Vault key

**Status:** active — implemented in the connector-tokens change (#50052 item 3); Wren's Vault-side
design check is pending on one point (the stored access token, §3.2).
**Author:** Tovi@narko (2026-12-14).
**Scope:** the service-OAuth token blob of a connector account (Google, Microsoft, GitHub,
Slack) and the per-account BYO client secret that rides in it. Not the provider-level saved BYO
client (`oauth_tokens::SavedClient`), not the MuxBus / AgentMux Cloud sign-in, and not the harness
sign-ins (#50049/#50050).
**Task:** #50052 item 3.
**Hard rule:** no new prompt of any kind on any platform. The Vault key the build already keeps is
the one key.

## 1. The ask

The audit (#50051, §2.2) found the largest remaining class of provider credentials outside the
Vault: one `secret_store` blob per connector account, `{access_token, refresh_token, expires_at,
client_secret}` as JSON, read and rewritten by srv on every connector use and refresh. The operator
wrote that item 3 "should all be in the vault"; Wren's Vault-side answer is that machine secrets go
in a **sealed column**, not a Vault entry, because an entry drags in versions, history, sync,
shares, merge and export. She also said: never sync them.

## 2. What was true, from the code

- `crates/srv-core/src/identity/oauth_tokens.rs`: `TokenBlob` is the JSON above; `KeychainSecrets`
  read and wrote it through `identity/secret_store` under the account id. `access_token_for` read
  it, refreshed within 60 s of expiry, and wrote the new blob back. `bearer_value` pulled
  `access_token` out for a launch/agent environment.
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

   Each row is sealed with the Vault key, ChaCha20-Poly1305, associated data
   `connector-token-v1:<account_id>`, so a row copied to another account does not open. The table is
   in no sync collection: these tokens never leave the machine.
2. **The whole blob is sealed, access token included.** Wren's answer to the entry design was to
   keep no access token at rest, because an entry's refresh would write a history row every hour. A
   sealed column has no history, and dropping the access token would break a provider that issues no
   refresh token: GitHub's device flow returns only an access token, so with no stored one the
   account would need reconnecting after every srv restart. **Open with Wren:** whether she insists
   on no stored access token (then GitHub needs its own answer), else this stands.
3. **One store handle, the `attach_store` pattern.** A `ConnectorTokens` unit struct owns the global
   `Arc<Store>` (`github_tokens::attach_store` is the existing pattern), attached in
   `bootstrap/stores.rs` before anything can read a token. `TokenSecrets` keeps its shape, so the
   callers change one type name.
4. **Migration on read, and a boot pass.** A row does not exist for an account yet: read the
   `secret_store` entry, seal it into the row, read it back (the same `opens_with_key` check the
   signing-key pass uses), and only then delete the OS entry. A boot pass walks every OAuth account
   and does the same, so a token nobody reads still moves. Anything that fails leaves the OS entry
   exactly where it was, and the next read tries again.
5. **Writes seal when the key is readable; otherwise they stay in `secret_store`.** A connect or a
   refresh must not make the Vault key (no new prompt, and a key made by one build can be one another
   build owns). With no key readable the blob goes to `secret_store` as before; the next read or the
   boot pass seals it once a key exists.
6. **Fail-closed.** A sealed row that does not open is an error, never "no token": the account reads
   as needing to be connected again, with the restore-the-Vault-key line. `seal::key(true)` must
   refuse while a sealed connector row exists: `seal_and_attach_token_index` counts them with
   `seal::note_sealed_data()` before any pass can make a key.
7. **Transcript withholding.** A value read out of a sealed row is registered with
   `transcript::withhold`, as the keychain reads were.

## 4. What changed

- `backend/storage/connector_tokens.rs` (new): the table, seal/open, load/save/delete, the count,
  and its tests.
- `backend/storage/migrations.rs`: the table in `run_identity_store_schema`.
- `srv/bootstrap/store_attach.rs`: a sealed connector row sets `seal::note_sealed_data()` before the
  signing-key pass.
- `srv/bootstrap/stores.rs`: attach the identity store, run the boot migration.
- `identity/oauth_tokens.rs`: `ConnectorTokens` (sealed first, migration on read, sealed write with
  the `secret_store` fallback), `delete_sealed_connector_token`, the boot migration, and the
  `delete` seam.
- `identity/resolver/secret.rs`: an OAuth account's value comes from `access_token_for` (which reads
  the sealed row), not from a second read of the blob.
- `identity/cleanup.rs`, `srv/server/app_api/identity.rs`: an account's deletion removes the sealed
  row beside its old OS entry.
- `google_handlers`, `oauth_client`, `github_tokens`, `github_installs`, `identity_delete`: the one
  type name.

## 5. What breaks, and the limits

- `resolve_account_secret` for an OAuth account no longer falls back to a stored access token when a
  refresh fails: the refresh error becomes the resolution error. With the blob sealed (including the
  access token) `access_token_for` already uses the stored token when it is not due.
- The OS entry is deleted only after the sealed row reads back. A copy of the secret store, a keychain
  backup or a crash dump made before the pass can still hold the old blob; srv rewrites only what it
  writes.
- Once a row is sealed, a build that does not seal these tokens must not run: it would read the
  absent OS entry as no token, and its next refresh would write a plaintext blob back.
- The saved provider-level BYO client secret (`SavedClient`) is a separate entry and is not in this
  change; it is a one-entry, provider-level secret already in the OS store. Follow-up.

## 6. Tests

- `connector_tokens.rs`: seal/open round trip (the sealed bytes hold no plaintext), the AAD bound to
  the account (a row moved to another account does not open), delete, the count.
- `resolver::secret`, `oauth_tokens`, `oauth_client` and `cleanup` suites pass with the new seam.
- The boot migration and the no-key fallback are reviewed by reading; a unit test for them needs a
  process-global store and a file `secret_store`, which the suite cannot give twice.

## 7. Docs

`agentmuxai/agentmux-docs` `src/content/docs/security/identity-credential-storage.md`: the connectors
paragraph and the credential table say the token blobs are sealed in `shared/identity-store.db`.
Held for the release that carries the code.
