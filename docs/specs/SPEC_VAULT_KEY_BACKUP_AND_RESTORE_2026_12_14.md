# SPEC: The Vault key has a backup and a restore

**Status:** active — Vault-side reviewed by Wren (2026-12-14, no blocking finding); built in #50130 (spec #50188).
**Author:** Tovi@narko (2026-12-14).
**Scope:** the single Vault key in `secret_store` (`vault-key`), which seals the Vault's entries and the machine secrets sealed with it since #50052. Not the reset path (#50114, Wren), not the `.vault` / `.kdbx` / plain entry export, not syncing, not browser cookies or provider CLI files.
**Hard rules:** no new prompt of any kind; no syncing a machine secret; the Vault key stays in the OS keychain or the headless file store (never a new home); the reset path stays a separate, explicit action and is never implied by a failed read.

## 1. The ask

After #50052 (item 2, PR #10059) the LAN, jekt, legacy WAN, host-LAN and `wan.db` signing private keys are sealed with the Vault key, not only in Vault entries. They cannot be re-derived. If the Vault key is lost, the machine's LAN/WAN identity and every pin a peer holds for it are lost; the Vault's entries and the other sealed machine secrets stay unopenable until the key is back. Today the only recovery is the person-initiated reset (#50114), which drops the pins.

This change gives the person a way to keep a copy of the key and put it back, and says in the docs exactly what that protects and what it does not.

## 2. What is true today

- **One key, two homes.** `seal.rs` keeps one 256-bit key in `secret_store` under `vault-key`:
  - **Desktop:** the OS secret store: Windows Credential Manager (a per-user item), the macOS login Keychain (an item trusted only to the signed server `ai.agentmux.srv`, its team and partition), or the Linux desktop's Secret Service (GNOME Keyring / KWallet).
  - **Headless:** the file store `shared/secrets/<sha256 of acct:vault-key>` under the shared directory, one owner-only file (mode `0600` in a `0700` folder). Since #10049 each file is sealed by `systemd-creds` where it works (Linux, TPM2 or the host key), by Windows DPAPI (user scope, machine scope as the fallback), and otherwise is protected only by file permissions.
- **What the key opens:** every Vault entry's secret parts and earlier versions; agent identity tokens; agent environments (agent and pane); the machine's signing keys listed above; connector OAuth tokens and saved BYO clients; sealed provider sign-ins (Codex); and, on a file store where the machine protection is not usable, the other secret-store files sealed with the Vault key. On a system with `systemd-creds` or DPAPI the other secret-store files are sealed by that machine, not the Vault key.
- **Loss:** a missing or unopenable key is fail-closed everywhere (`seal::key`, the signing-key reads, connectors, tokens, environments). No new key is made while sealed data exists. A new identity is never minted over a sealed row.
- **Existing export does not cover it.** The Vault's export (`.vault`, `.kdbx`, CSV, JSON) carries entries only: system/machine secrets and sealed columns are never in it, and it has no copy of the Vault key. Importing entries into a new Vault seals them with that machine's key and does not bring back a LAN/WAN identity.
- **What the person can do today:** restore the keychain item or the file by hand where the OS still has one, or reset (#50114). The docs currently say there is no backup.

## 3. Design

### 3.1 A key backup file, separate from the entry export

A `.vaultkey` file: an age file encrypted to a passphrase, the same construction as the `.vault` entry export (age's scrypt recipient, the same 8-character minimum, "Suggest one" and strength meter). Its plaintext is one JSON object:

```json
{ "format": "agentmux-vault-key", "version": 1, "created_ms": 0, "app_version": "0.60.x", "key_check": "<64 hex>", "key": "<64 hex>" }
```

- `key` is the 32-byte Vault key, hex. `key_check` is `hex(sha256("agentmux-vault-key-check-v1:" || key bytes))`: a non-secret fingerprint used to tell "already this key", to catch a mismatched file and for the activity line's outcome. The format is versioned so a future change can read this one.
- **Separate from the entry export on purpose.** A `.vault` export is how entries travel to another password manager; it must not carry the machine key. The key backup is one named file the person chooses to store, about the key only.
- Written atomically and owner-only (`write_atomically` plus the owner-only mode/ACL helper), never through a path an agent chooses, with the same "that folder is synced" warning the export dialog gives. The key is held in a `Zeroizing` buffer, never logged, never in a transcript (`withhold_sources`), never in the Vault's activity.
- Backup **never creates a key**: with no key stored, or a key that cannot be read (e.g. the macOS consent case), it fails and writes no file.
- Restore reads at most a small fixed size (a key backup is under 1 KiB; refuse larger), requires the age file and the format/version, and fails cleanly on a wrong passphrase or a damaged file. A file that is not a Vault key backup is never treated as one.

### 3.2 Desktop: the Vault pane

The Vault pane's **Kept by AgentMux** section lists the secrets AgentMux keeps for itself; it gains a **Vault key** row saying where the key is kept on this platform and two actions, **Back up…** and **Restore…**, opening one small panel each (no window modal):

- **Back up** asks for the passphrase (twice, with Suggest one and the strength meter; the same rules as the `.vault` export) and says plainly that the file opens the whole Vault and the machine secrets sealed with the key. It shows where the file will be saved (the host's native save dialog, like Export), warns when it is a synced folder, and writes the file. When no key exists yet it says so and writes nothing.
- **Restore** picks the backup file (host's native open dialog), takes the passphrase, checks the key against this machine's sealed data (3.4), then writes the key into the same `secret_store` entry. The answer says what happened, in words: restored (with what opens again), already this key, or refused with why and "nothing was changed".

Host operations on `POST /api/v1/host/vault` (host IPC token, as every other Vault write): `key_backup`, `key_restore`; the kept list reports the key's home and whether a key is already readable here (from the key this process already holds; drawing the list never reads the secret store, so it cannot ask for consent or unlock). No new route and no agent operation is added: `POST /api/v1/vault` list/show/health gain nothing about the key, and the operations live only in the host-only route (the route-audience snapshots already pin `/api/v1/host/vault` as app-only; a test pins that these op names are not reachable from any agent route).

### 3.3 Headless: `agentmux vault-key`

A headless server has no host, so its web page cannot call the Vault pane's host route. The key is backed up and restored from the server host's terminal:

- `agentmux vault-key backup <FILE>` — writes the `.vaultkey` file from the key in the store the server uses (the file store, or the keychain when the server was set up with `--secret-store keychain`).
- `agentmux vault-key restore <FILE>` — checks and installs the key into that store.

The passphrase is typed at the terminal without echo (twice on backup); for a person's own script the file can be named with `--passphrase-file` (read from a file the person owns, never from a command-line argument or an environment variable, so it does not show in a process list). Values are never printed or logged.

The commands run as the `agentmux-srv` program (the CLI hands them to it, as `agentmux open` / `account` do) so the operation has the same code identity and the same secret store as the server: on macOS that is what lets the Keychain item be read without a prompt, and on Windows/Linux the account that can open the store is the one the operation runs under. `backup` works with the server running or stopped. `restore` needs the server stopped: the CLI checks the channel's running server and refuses if one is running, telling the person to stop it, restore the key, then start it again. With no server, the srv program opens the data files of the channel and of **every other channel/version under the home** read-only for the check (3.4 step 3) and writes only the secret store entry and the activity line.

### 3.4 What restore does

1. Decrypt and validate the file (format, version, 32-byte key, `key_check`).
2. Read the key stored now, without creating one:
   - **same key**: answer "this is already the Vault key on this machine"; nothing is written; one activity line records `restored the Vault key` with outcome `already the key`.
   - **no key** or **a different key**: go on to verify the backup key against the sealed data.
3. **Verify by opening the existing sealed rows, before writing anything (no schema change, no key-check row in the database).** The Vault key is one secret store item shared by every channel and installed version on the machine, so the check covers **every AgentMux channel and installed version's stores under the home** (`channels/<channel>/versions/<version>/data/db/objects.db`, channel `wan-identity/wan.db`, dev and legacy folders), the shared identity store (`shared/identity-store.db`, which holds the Vault entries and the host's shared LAN keys), the shared definitions (`shared/agents/definitions`) and the file store, not only the channel the restore runs from. Every sealed row that exists must open with the backup key:
   - **the Vault:** every row of `db_vault_entries` — every Vault, active and archived, and logins kept for a browser profile (a profile's sign-in Vault, including a copy of a login shared with an agent) — and every row of `db_vault_versions`, opened with the Vault key bound to the entry's id (the same associated data the rows were sealed with);
   - **the machine secrets, in every channel/version's stores:** the signing keys (the channel object store's tables, the host's `db_host_lan_keys` and `wan.db`), agent identity tokens, agent environments and pane environments, connector OAuth tokens and saved clients, sealed provider sign-ins (Codex);
   - **the file store** (headless, no system sealing): an entry file that is still plain, or is sealed by `systemd-creds`/DPAPI, is not checked (a plain entry passes); one sealed with the Vault key must open.
   A row that is still plain (not yet sealed) is treated as passing, not failing. A shared Vault's sync records sealed under its own collection key are not in these tables and are not checked; if a shared Vault is later kept under a key of its own, its rows are left out of the check and the docs say so. Today every local row of `db_vault_entries` and `db_vault_versions` is sealed with this machine's Vault key.
   If any sealed row does not open with the backup key, the restore is refused: nothing is written, the stored key is left exactly as it was, and the answer says the backup key does not match the sealed data on this machine. If no sealed data exists at all (a fresh data folder), the key is installed with nothing to check. The reset path is never mentioned, offered or performed.
4. **Never replace a working key.** If a different key is stored now and it opens the sealed data, the restore is refused ("this machine already has a Vault key that opens its sealed data; nothing was changed"). A stored key is replaced only when there is no key, or the stored key does not open the sealed data and the backup key does (the stored item was wrong or damaged); with no sealed data, the backup key replaces a different stored key harmlessly. A stored item that is not a valid key at all (damaged or not hex) counts as damaged and is replaced when the backup opens the data; a keychain read or consent error is still a refusal, not a replacement.
5. **Take the Vault key lock for verify-then-write.** A process-wide Vault key lock (an `RwLock<()>` in `vault`) is held across the verification, the write of the key and the update of the cached key, so a row written in between cannot be sealed with the old key and find itself under the new one. A restore takes its **exclusive** side; **every write that seals with the Vault key takes its shared side at its entry before any store or pool lock** (re-entrant on its thread), so writes still run beside one another and only contend with a restore: the Vault's entries and versions (insert, update, capture, import, account key, sync take, version restore and rotation finish), agent identity tokens (mint, rotate, boot seal), agent and pane environments (content writes, boot seal, block/object and raw updates and transactions), connector tokens and saved clients, sealed provider sign-ins (seal, materialize, resync, release), and host, agent and WAN signing keys (mint, rotate, claim/replace/supersede, boot seal). The lock is released before the answer is built.
6. **Install and take effect.** Write the key with `secret_store::put_plain("vault-key", hex)` — the same single entry the build already owns, so no second item and no new prompt; the file store writes it owner-only and sealed by DPAPI / `systemd-creds` where that is the active protection. Then:
   - put the key in `seal`'s process cache (`seal::install_key`; tests keep using the test key);
   - clear the signing-key refusal (`signing_key_seal`), re-verify every sealed signing key so the process's status goes back to healthy;
   - rebuild the channel's agent-token index (`attach_token_index`) so running agents' tokens attribute again;
   - **drop what holds decrypted material**: the pending one-time-code import tokens (`code_import`), the staged import tokens and export passes (`transfer`, `pass`), the OAuth token pairs kept only in memory when they could not be sealed (`oauth_tokens`), and any cached sealed-part reads (e.g. the connector token cache), so nothing opened under the old key stays in memory;
   - drop the key bytes held by the restore;
   - re-run the Vault's own list so the pane's problem line clears, and publish the Vault change.
   A running agent gets its signing keys at its next `GET /agentmux/agents/self/keys` fetch; a connector account whose refresh failed while the key was missing may still ask to be connected again, which the message says. A restart is never required to read sealed data; the docs say to restart only if anything still reports the key as missing.
7. **Activity.** One line per backup or restore attempt, recorded by the person (host-only; never agent-initiated), with who, when, the file name, and the `key_check` outcome (matched, already the key, or refused and why) — never a key byte and never a file's contents. A failed restore is a line too. Actions: `backed up the Vault key`, `restored the Vault key` (`outcome`: `done`, `already the key`, `refused: ...`).

### 3.5 What the backup protects, and what it does not

**Protects:** the Vault key itself, for the data on this machine or a copy of its data folder. Restoring it opens again, if the data files are still there: the Vault's entries and versions; the machine's LAN/WAN jekt signing keys (so the machine's identity and the pins peers hold for it keep working); agent tokens (they re-mint anyway); agent environments; connector tokens; sealed provider sign-ins.

**Does not cover:**
- the Vault entries, the databases or any other file: the key backup is not a backup of the data. If the data folder is gone, the key alone restores nothing; `.vault` / `.kdbx` exports bring entries back (and carry no signing keys, tokens, environments or sealed sign-ins), and a fresh machine gets a new LAN/WAN identity and no old pins;
- other `secret_store` entries not sealed with the Vault key: the MuxBus / AgentMux Cloud sign-in, legacy account keys, browser HTTP-auth entries, the Vault history's chain head (on a desktop these are protected by the OS keychain, not the Vault key) — on a file store without system sealing, an entry that is sealed with the Vault key opens again with the restored key, but the key backup does not contain those entries;
- browser profiles and cookies, provider CLI sign-in files not sealed by AgentMux, transcripts, WAL/SHM, earlier backups or crash dumps;
- portability: restoring the key (and a copy of the data folder) on a second machine that runs beside this one clones this machine's identity; keep one copy. Anyone with the file and its passphrase can open the Vault key and therefore everything sealed with it; a cloud-synced folder may keep copies after the file is deleted;
- storage or prompts: it adds no keychain item, no sync collection, no new prompt, and does not change where the key lives.

### 3.6 The reset path stays separate (#50114)

- This change builds no reset, no "make a new key" action, and no button that clears sealed rows. A failed read or failed restore never offers, implies or performs a reset; its words are about restoring the key and say that nothing was changed.
- After a reset (#50114) makes a new key, the old backup no longer opens the data sealed with the new key; restore's verification refuses it. The docs say to make a fresh backup after a reset.
- The new key a reset makes gets its own backup the same way; no coordination with #50114's code is needed beyond both using the same `secret_store` entry.

## 4. Per-platform summary (for the docs)

| Platform | Where the key lives | Backup / restore |
|---|---|---|
| Windows desktop | Credential Manager item `vault-key` (per-user, DPAPI) | Vault pane > Kept by AgentMux > Vault key |
| macOS desktop | Login Keychain item, trusted to the signed server (`ai.agentmux.srv`, team, partition) | Same; a dev build reads it only through the srv it is (the existing consent rule, no new prompt) |
| Linux desktop | Secret Service (GNOME Keyring / KWallet); the key is made at the first Vault operation, not at boot | Same |
| Headless (Windows/Linux/macOS) | File store `shared/secrets/<sha256 of acct:vault-key>`: sealed by `systemd-creds` (Linux) or Windows DPAPI (user, else machine scope) where usable, else an owner-only `0600` file in a `0700` folder; or the OS keychain if set up with `--secret-store keychain` | `agentmux vault-key backup <FILE>` / `agentmux vault-key restore <FILE>` on the server host |

## 5. Tests

- Core round trip under `seal::use_test_key()` and a temp file store: backup file holds no plaintext key, opens to the same key; wrong passphrase and damaged/foreign files refused; backup with no key stored refuses and writes no file; `key_check` matches and a tampered key fails validation.
- Restore into an empty store sets the key; same key says already and writes nothing; a different working stored key is refused and the old key stays; a wrong stored key is replaced when the backup opens sealed data; a backup key that opens no sealed data is refused and changes nothing.
- Verification per sealed family: a wrong key is refused when sealed data exists in `db_vault_entries` (active, archived, another Vault, a browser-profile login, a shared login), `db_vault_versions`, connector tokens/clients, host LAN keys, agent tokens, agent environments, pane environments, sealed sign-ins, object-store signing keys or `wan.db`; a plain row passes; no sealed data allows the install.
- The write lock: restore holds it across verify-then-write; a Vault write waits and seals with the new key.
- After restore in-process: `seal::cached()` is the restored key; the signing-key refusal is cleared and all keys verify; the token index is rebuilt; a Vault entry lists with its parts; pending one-time-code imports, staged imports, export passes and the connector cache are empty.
- Restore never touches the reset path: no sealed row is deleted and no error text mentions reset.
- Host ops require the host token and are not reachable from any agent route; the kept list shows the key's home.
- CLI: backup and restore with a temp file-store directory and passphrase from a file / stdin; a missing key, wrong passphrase, mismatched data and a working stored key each exit non-zero and change nothing; no key is printed.
- UI: the Vault key row and both panels (passphrase rules, sync-folder warning, the wording that the file opens the whole Vault, refused/already/restored answers); existing Vault tests updated.

## 6. Docs (agentmux-docs, same release)

- `security/identity-credential-storage.md`: the Vault key's home per platform (including the #10049 file protection), what it opens, and the backup/restore: what a `.vaultkey` protects, what restore does, what it does not cover, the reset staying separate. Replace the current "there is no backup screen yet" sentence.
- `vault.md`: the Vault key row under Kept by AgentMux, Back up and Restore, passphrase and synced-folder warning, what restore does and does not cover, `.vaultkey` format.
- `headless-server.md`: `agentmux vault-key backup/restore`, the file store's location and protection per OS, passphrase entry (`--passphrase-file` for scripts), what to do after restore.
- A changeset in agentmux and one in agentmux-docs. The docs PR is opened with the `hold` label naming the release that carries the code, and merged only after that release deploys (the same rule as #403/#409).

## 7. Vault-side review (Wren, 2026-12-14): folded in

No blocking finding. Agreed and folded in above:
1. Separate `.vaultkey` file — entries export must never carry the machine key.
2. Verify by opening the existing sealed rows, no schema change. A row still plain passes (including a table in an older version's store that predates the `sealed` column); archived versions (`db_vault_versions`) and entries of every Vault are counted; a shared Vault sealed under its own key is left out of the check and the spec says so; a sealed copy a browser profile keeps of a shared login is included when sealed with this key (§3.4 step 3).
3. Overwrite rule agreed, plus: take the Vault's write lock for verify-then-write, and drop the in-memory key bytes after (§3.4 steps 5–6).
4. After restore also clear what holds decrypted material: pending one-time-code import tokens, pending import/export tokens, and cached sealed-part reads (§3.4 step 6).
5. Activity records who, when, file name and `key_check` outcome, never key bytes; a failed restore is a line too. Both ops stay host-only; no agent route can reach them (§3.2, §3.4 step 7).
6. The backup passphrase prompt uses the export's strength rules and says the file opens the whole Vault (§3.2).
