# SPEC: The headless Vault key is protected by the machine where it can be

**Status:** active — built in PR #10049.
**Author:** Wren@narko (2026-12-14).
**Scope:** the file store (`--secret-store file`) of a headless server, which holds the Vault key and every other secret that is not in the Vault. Not the desktop (the OS keychain), not the Vault's own entries (already sealed with the Vault key), not the other items of the same security push (agent environment values, browser cookies, the signing keys).
**Hard rules:** no new prompt of any kind (DPAPI is called with its prompt forbidden); no new Vault key is ever made while sealed data exists; a failure leaves every entry exactly where it was.

## 1. What is true today

- `agentmux setup` already chooses the operating system's keychain on Windows and macOS, and tries the Secret Service on Linux. The file store is what a server uses where no keychain works: a Windows service (its virtual account has no Credential Manager), a Linux host with no keyring, a container, or a server started with `--secret-store file`.
- On Linux the file store is sealed by `systemd-creds` where it works (TPM2 when the machine has one, else the host key), but only the entries **written after** it was found usable. An older plain file, the Vault key's among them, stays plain until something rewrites it.
- On Windows the files are owner-only (an access list for this account and the system) and nothing more.

## 2. What it does

1. **Windows: the entries are protected by DPAPI.** Each file holds the entry as `CryptProtectData` made it, bound to the file name as entropy, with `CRYPTPROTECT_UI_FORBIDDEN`. Startup runs a round trip of a random value and uses the **user scope** (only this account on this machine can open it); where that does not work (an account with no loaded profile) it tries the **machine scope** (any account on this machine can open it; a copy elsewhere cannot). If neither works, the other entries are sealed with the Vault key once it is read (the file store's own fallback), the Vault key's own file stays a plain owner-only file, and the notice says why.
2. **Linux: unchanged way, and now complete.** The `systemd-creds` way is the same; `doctor` already shows TPM2's answer.
3. **Entries an older build left plain are sealed at startup, the Vault key's file included**, by whichever way was found usable. An entry is replaced only after the sealed bytes open back to the same value; a file that cannot be sealed stays as it was and the start-up log says so. Only files this store made (named by a SHA-256) are touched, never a temp file a write is still making. Nothing is made at startup: this pass seals what exists and creates no key.
4. **macOS and any other system: said, not changed.** There is no system file sealing there; the entries other than the Vault key's own are sealed with the Vault key once it is read, the Vault key's file is protected only by its file permissions, and the notice says so and that the keychain is the protected store.
5. **Said in three places:** the start-up log's `secrets` line, `agentmux doctor` (its `secrets` check, which now also names the keychain when that is the chosen store), and the headless docs.

## 3. What it protects against, and what it costs

- **Protects against** a copy of the secrets folder alone: a backup, an image, a synced folder, a stolen disk image. Under the user scope another account cannot open it, and neither can another machine.
- **Does not protect against** a program running as the same account, which can ask Windows (or `systemd-creds`) to open it.
- **Costs.** An entry protected this way cannot be opened after its account's profile is deleted or an administrator resets its password, or when the data is moved to another machine. For the Vault key, that means the Vault's entries stay sealed until the key is put back. Nothing is silently remade: a file that cannot be opened is an error that says so. A key backup is its own task.

## 4. Tests

The sealing code is tested with a stand-in that protects by hex, bound to the name: a sealed file opens to the value and holds no plain text; a file copied under another name does not open; a file that cannot be opened is an error and never read as plain text; a plain file still opens; startup seals every plain entry once, the Vault key's included, and leaves a temp file and a stranger file alone; an entry that cannot be sealed stays as it was while the others are sealed; a sealed value that does not open back is never written over the plain one; with no way to seal, nothing changes. On a Windows runner the real DPAPI round-trips a value, binds it to its name and passes its own self-test. `doctor`'s line is tested for each way.
