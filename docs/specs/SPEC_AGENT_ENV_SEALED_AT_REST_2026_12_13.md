# SPEC: An agent's environment is sealed at rest

**Status:** active — the agent environment is sealed in `db_agent_content` in this change.
**Author:** Agent2-5@narko (2026-12-13).
**Scope:** the `env` content of an agent definition (`KEY=VALUE` lines, `backend::agent_env`), stored in
`db_agent_content` and mirrored into the shared definition record. Not the harness sign-ins, not the
agent identity token (`SPEC_AGENT_IDENTITY_TOKEN_SEALED_AT_REST_2026_12_13.md`), not the keys that already
live in Vault entries and are named by `vault:<id>`.
**Hard rule:** no new prompt of any kind on any platform. The text is sealed with the Vault key the build
already keeps; no OS keychain item, UAC step or keyring unlock is added, and the key is never made while the
Vault holds entries.

## 1. The ask

A key a person types into My Agents (`ANTHROPIC_AUTH_TOKEN=…`) is a secret. It must not sit in `objects.db`, its
WAL, or the shared definition record as readable text, the same way no Vault entry does.

## 2. What is true today, from the code

- The environment is one `content` cell, `content_type = "env"`, per agent (`agent_content_set`, `agent_content_get`,
  `agent_content_get_all`). Readers: the editor (`getagentcontent`), `Agents env_get` and `env_set`, the launch
  (`agent_open_steps`), the runtime picker, native-memory file lookup, template copy and the launch-cost estimate.
- Every local write is mirrored into the shared definition record (`def_registry_mirror`), which every channel
  reads; an agent with no local row is read from that record.
- The text is plain in both places.

## 3. Design

1. **The sealed text lives in the same cell.** `agentmux-sealed-env:1:<hex>`, where the hex is
   `vault::seal::seal` of `{"env": <text>}` with associated data `agent-env:<agent id>`, so a sealed environment moved
   to another agent's row does not open. Keeping the cell means the shared definition record carries the sealed
   form with no second column to keep in step.
2. **Writes seal, reads open, both in the store.** `agent_content_set` seals an `env` blob that holds a value, after
   opening it back and comparing; `agent_content_get` and `agent_content_get_all` return the text. No caller changes.
3. **Only a value is sealed.** An environment of comments, blank lines, empty values and `vault:<id>` references
   holds nothing to protect and stays plain. A commented-out line that looks like a secret counts as a value.
4. **The key is the one this process holds** (`seal::cached`), never read from the OS on a write or a read, so an edit
   or a launch never waits on a keychain. A write made before the key is held is stored plain and sealed by the next
   start.
5. **Boot pass.** `Store::seal_agent_envs` runs after the shared registry is attached and before anything reads an
   environment. It finds the key the way the identity-token pass does (`storage/seal_boot.rs`): a key already read, else
   the stored key, else a new key only to seal a plain row, only while the Vault has no entries, and only where that
   cannot wait on a person at startup. Each plain row is sealed, opened back and compared, and replaced only if it still
   holds the text that was read; a row it cannot seal stays exactly as it was. The shared record of each sealed agent is
   rewritten with the sealed cell.
6. **The plaintext does not survive in the file.** With `secure_delete` on the pass runs `VACUUM` and a truncating WAL
   checkpoint, then puts the setting back. A marker row (`db_agent_env_seal`) records that the rewrite finished; one that
   could not run is retried at the next start.
7. **A sealed environment the key can't open is an error, never an empty environment.** `agent_content_get` returns the
   error; `agent_content_get_all` leaves that blob out and logs it, so the agent's instructions and other blobs still read.
   The key is unavailable only where the boot pass could not read it (see section 4); every such case is logged.

## 4. What this does not protect

- A process running as the person can read the Vault key and the database, exactly as it can reach the Vault.
- While a row is one the pass could not seal (no key made at startup: a Linux keychain with no Vault key yet, a macOS
  build that is not a release build) the text is plain until the next start that can seal it.
- The OS, a backup, an older copy of the shared definition record, or the disk's free space may still hold text written
  before this change; the pass removes the database's copy and rewrites the current record, not every historical one.
- An agent's launch hands the values to its process environment: the agent and anything it runs can read them.
- Another channel or an older build that reads the shared record sees the sealed cell, which is not a `KEY=VALUE` line, so
  it launches without that environment until it is upgraded.

## 5. Tests

`crates/srv-core/src/backend/storage/env_seal_tests.rs`:

- a write with a value is stored sealed, holds none of the text, reads back as written, and the shared record holds the same sealed cell;
- an environment with nothing to protect stays plain; a commented-out credential is sealed; other blobs are never sealed;
- a sealed environment moved to another agent's row, or changed, does not open; a damaged cell is an error;
- the boot pass seals a plain row, clears it, refreshes the shared record, records the rewrite, puts `secure_delete` back, and a second pass does nothing;
- with no key the pass leaves every row exactly as it was; a row edited while the pass ran is not replaced by the older text;
- a copy to a new agent is sealed for the new agent; a cross-channel agent reads its sealed environment from the shared record.
