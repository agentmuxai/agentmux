# SPEC: A person can reset a lost Vault key

**Status:** active — the reset and its host operations are built (#50114). Remaining: the Vault pane's panel and an agent's request for it.
**Author:** Wren@narko (2026-12-22).
**Scope:** the single Vault key, when it can't be had from anywhere. Backup and restore are `SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md`.

## 1. The ask

While data sealed with the Vault key exists, no new key is made, because it could not open that data. When the key is gone for good, the person needs one deliberate way to give that data up and start again. It is never automatic, and an agent can ask for it but never do it.

## 2. When it is offered

Only when this process holds no key **and** the secret store has no key that decodes, and something is sealed. A store that can't be read (locked, access refused) is not a lost key: the reset is refused and nothing changes.

It is also refused:

- **From another secret store.** When the key is made, read or restored, AgentMux records beside the identity store which secret store holds it (its name, and the key's public fingerprint; never the key). A reset from a build that uses another one (a Headless server, or a build with its own keychain item, on the same data) is refused and names the recorded one. A record that can't be read refuses too.
- **While another AgentMux that shares this channel's key runs** (`stable`, the headless service and one with no channel name share one; any other channel has its own, so only itself). It may still hold the key and would go on sealing with it. The person is told to back the key up from there, or close it.

A sealed record that can't be read (a database, or a shared definition) stops the whole reset: nothing is left behind unsaid.

## 3. What it does

On the person's yes, in this order:

1. Lists every row sealed with the Vault key, where this channel's key was used, and nowhere else: each channel keeps its own key, so another channel's data is left alone. That is this channel's stores and definitions and the file store's entries sealed with the key; for `stable` and the headless service, which share a key, also the shared folder and the stores from before channels had folders.
2. Writes that sealed text to one owner-only file beside the identity store (`vault-key-reset-<time>.json`). AgentMux never reads it. If it can't be written, nothing is removed.
3. Removes those rows. **The Vault's entries and their earlier versions are not removed**: they stay, listed as unopenable.
4. Records the kept entries, in the store that holds each, as left behind by a reset (a digest of each sealed value).
5. Makes a new key and records "reset the Vault key" in the Vault's activity as the person.

If a step fails, the later ones don't run, and running the reset again finishes what is left.

| Sealed data | After the reset |
|---|---|
| Vault entries | kept, can't be opened |
| Signing keys (LAN, WAN, jekt, host) | new ones are made; paired peers have to pair again |
| Agent identity tokens | made again when the agent next starts |
| Agent and pane environments | typed again |
| Connected accounts and provider sign-ins | connected or signed in again |

A later restore is not checked against the entries left behind, so a backup of the new key can be restored. They are still opened, and counted, by a key that can open them.

After a reset, a backup of the old key is refused once anything is sealed with the new one, so the person is told to restore a backup **first** if they have one. AgentMux should be restarted afterwards so running agents pick up their new identity.

## 4. Who can do it

Two operations on the host-only Vault route: `key_reset_status` (what would be discarded) and `key_reset` with `confirmed: true`. No agent route reaches either.

## 5. The panel and the agent's request (next)

One plain panel in the Vault pane (no modal) says the key is missing, lists what is lost, says to restore a backup first and to back the key up from another open AgentMux if one still has it, and resets only on the person's button. An agent's request shows that panel with who asked and why.

## 6. Tests

Refused while the key can be had; refused from another secret store than the recorded one, and while another AgentMux that shares the key runs (another channel's doesn't count); refused without the yes; not reachable by an agent; the Vault's entries and plain rows are left alone; every other sealed row is removed; another channel's sealed rows are left alone; its sealed text is written first; nothing is removed when it can't be written; a backup of the new key is not checked against the entries left behind, while the old key still opens them and whatever is sealed afterwards is checked; a stored key that opens no sealed row does not block a restore.
