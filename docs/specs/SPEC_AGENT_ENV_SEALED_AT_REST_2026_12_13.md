# SPEC: An agent's environment is sealed at rest

**Status:** active — the agent environment is sealed in `db_agent_content` in PR #10051.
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
   rewritten with the sealed cell. The shared record of every sealed agent is also checked at each start, so a rewrite that failed
   or a record another build wrote is put right at the next start. Sealed environments that exist only in the shared registry
   (another channel's) count: they make the pass load the key, so a launch here can read them.
6. **The plaintext does not survive in the file.** With `secure_delete` on the pass runs `VACUUM` and a truncating WAL
   checkpoint, then puts the setting back. A marker row (`db_agent_env_seal`) records that the rewrite finished; one that
   could not run is retried at the next start. The environment pass runs first and, while agent tokens exist, leaves the
   rewrite to the token pass, which stamps both markers, so a start that sealed both rewrites the file once.
7. **No new Vault key is made while sealed agent data exists.** At startup, before any pass, the process notes whether an
   agent token or an environment is sealed (in this channel's rows or in the shared registry). While it does, `vault::seal::key`
   refuses to make a key, for every caller: the boot passes, the Vault's first entry and the capture path. A lost key therefore
   leaves the sealed data unopenable but never orphaned by a second key; restoring the key where it was kept is the way back.
8. **A sealed environment the key can't open is an error, never an empty environment.**
   - `agent_content_get` returns the error. A launch stops with a message that names the Vault key and the agent; it does not
     start the agent without its endpoint, model and key. `Agents env_get` and `env_set` report the same error.
   - `agent_content_get_all` (the editor, a template copy) returns a placeholder comment saying the environment is sealed and the
     key is not available. Saving the placeholder unchanged keeps the sealed environment; typing over it is refused with the reason
     and the sealed environment is left as it was. This holds for a cross-channel agent whose sealed environment is only in the
     shared record too. Where there is no sealed environment to keep, the placeholder is not saved: a fork of such an agent fails
     with the reason instead of leaving the copy without an environment, and an export names the agent and fails instead of
     writing a bundle that looks complete.
   - The key is unavailable only where the boot pass could not read it (see section 4); every such case is logged, and a start that
     seals environments logs which agents.

## 3a. The copy in a pane

Opening an agent copies its definition's environment into the pane's meta (`cmd:env` of the block in `db_block`), which
the pane keeps for as long as it exists. That copy is sealed too, in the object store's one serialisation path
(`storage/block_env_seal.rs`, hooked in `mux_obj_to_json`, `mux_obj_from_json`, `get_raw` and `update_raw`):

1. **Every non-empty string value of a block's `cmd:env` is sealed**, whatever its name: `agentmux-sealed-block-env:1:<hex>`,
   ChaCha20-Poly1305 with AAD `block-env:<block id>:<NAME>`, so a value moved to another variable or pane does not open. A name
   or value heuristic would miss an oddly named secret.
2. **Nothing that reads or writes a block changes.** Values are plain in memory, in events and on the wire; they are sealed
   when the block is written and opened when it is read. A write made before this process holds the key stays plain and the
   boot pass seals it.
3. **A value the key can't open is returned as stored**, never blank, so a block written back keeps it. It never reaches a
   process: the readers that build a process's environment (`meta_string_map`, so `cmd_env_of` and the agent controllers)
   skip it, and every start that reads the pane's environment (`resync_controller`, an agent message, `agent.send`) is refused
   first, naming the pane, the variable and the Vault key (`blockcontroller::refuse_sealed_env`). The agent's launch itself
   stops first when its definition environment can't be read (section 3, point 8).
   The row id is the argument of `get_raw`/`update_raw` (and the object's own id on a typed write), never an `oid` inside the
   value; a raw update stores the value with that id.
4. **The boot pass seals the blocks already stored.** It runs with the agent environments (same key policy, same
   "no new Vault key while sealed data exists" guard, which counts sealed panes too), seals each block after opening the sealed
   copy back and comparing it, replaces the row only if it still holds the data that was read, makes no version change, and
   shares the one `VACUUM` and WAL checkpoint of the start.
5. A `cmd:env` held as a JSON string (a shape the readers accept) is sealed the same way and stays a string. No writer in the
   tree stores that shape today (the writers are object-shaped: `agent_open_steps.rs`, `account_episodes/switch.rs`,
   `identity/foreign_dir.rs`); it is handled so a block from elsewhere does not keep plain text.

6. **Code that reads `db_block` itself opens and seals through the same module.** The slug migration's S7 opens a pane's
   sealed values to find the identity variables, and seals the pane again when it writes; a pane of the agent being renamed
   whose values it can't open stops the rename, naming the pane, instead of leaving the old identity behind.

## 4. What this does not protect

- No rollback: an older build reads a sealed pane value as the sealed text and starts the pane with that text as the
  variable's value; downgrading after this change leaves the panes' sealed values unreadable there.

- A process running as the person can read the Vault key and the database, exactly as it can reach the Vault.
- While a row is one the pass could not seal (no key made at startup: a Linux keychain with no Vault key yet, a macOS
  build that is not a release build) the text is plain until the next start that can seal it.
- The OS, a backup, an older copy of the shared definition record, or the disk's free space may still hold text written
  before this change; the pass removes the database's copy and rewrites the current record, not every historical one.
- An agent's launch hands the values to its process environment: the agent and anything it runs can read them.
- Another channel or an older build that reads the shared record sees the sealed cell, which is not a `KEY=VALUE` line, so
  it launches without that environment until it is upgraded, and its environment editor shows the sealed text: saving there
  replaces the environment with that text.
- A channel whose Vault key is not this one (an isolated instance with its own file store) can't open a cell sealed here, and one
  sealed there can't be opened here. In either case the agent's launch stops with the reason above.
- An agent export writes each agent's environment as text, so the exported file holds the values in the clear; a fork or an
  import goes through the store and is sealed again under its own agent id.

## 5. Tests

`crates/srv-core/src/backend/storage/env_seal_tests.rs`:

- a write with a value is stored sealed, holds none of the text, reads back as written, and the shared record holds the same sealed cell;
- an environment with nothing to protect stays plain; a commented-out credential is sealed; other blobs are never sealed;
- a sealed environment moved to another agent's row, or changed, does not open; a damaged cell is an error;
- the boot pass seals a plain row, clears it, refreshes the shared record, records the rewrite, puts `secure_delete` back, and a second pass does nothing;
- with no key the pass leaves every row exactly as it was; a row edited while the pass ran is not replaced by the older text;
- a copy to a new agent is sealed for the new agent; a cross-channel agent reads its sealed environment from the shared record.
- a sealed environment the key can't open reads as an error, shows as the placeholder, and a save of the placeholder changes nothing while a save of other text is refused;
- a sealed environment that exists only in the shared registry is counted, so the key is loaded at start;
- a start that sealed both environments and tokens rewrites the file once, and both markers are stamped;
- a launch stops, naming the agent and the Vault key, when its environment can't be opened (`agent_open_steps_tests.rs`).
- the placeholder is refused for an agent with no sealed environment to keep (a fork), and typing over a sealed environment held only in the shared record is refused.
- (`storage/block_env_seal_tests.rs`) a block is stored with its environment sealed and read back plain by every read; an update and a raw update keep it sealed; a value is bound to its pane and variable; a value the key can't open is returned as stored and survives a write-back; the boot pass seals stored blocks once, with no version change, and records the rewrite; other kinds of object are untouched.
