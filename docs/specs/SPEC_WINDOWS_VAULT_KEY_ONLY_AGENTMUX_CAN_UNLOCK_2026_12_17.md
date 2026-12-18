# SPEC: Windows: the Vault key only AgentMux's own signed server can unlock

**Status:** active — approved; the pure core (messages, key file, versions, caller rules) is built in the first PR of #50406; the service, migration, panel and self-update are not built yet. Task #50405 (spec). The operator gave a freeze exception for this item.
**Author:** Wren@narko (2026-12-17).
**Scope:** the one Vault key (`vault-key` in `secret_store`) on **Windows**, and a small Windows service the person turns on that holds it. Not the Vault's entries (sealed with the key already), not the other secret-store items (sealed with the Vault key since #50052), not macOS (the keychain item already trusts only the signed server), not Linux (section 7 says what is possible and leaves it for later).
**Hard rules:** optional and off by default, per machine; the one administrator prompt (UAC) appears only when the person clicks the button that turns it on (or off, or repairs it), never in an upgrade, a start or a sign-in; a failure leaves the key exactly where it was; no new Vault key is ever made while sealed data exists; no value, key or wrapped blob is ever shown, logged or sent to an agent.
**Baseline:** [SPEC_VAULT_KEY_AGAINST_OTHER_PROGRAMS_OF_THE_SAME_USER_2026_12_14.md](SPEC_VAULT_KEY_AGAINST_OTHER_PROGRAMS_OF_THE_SAME_USER_2026_12_14.md) (the server refuses other programs reading its memory), [SPEC_HEADLESS_VAULT_KEY_PROTECTED_BY_THE_MACHINE_2026_12_14.md](SPEC_HEADLESS_VAULT_KEY_PROTECTED_BY_THE_MACHINE_2026_12_14.md) (DPAPI on the file store) and [SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md](SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md) (the `.vaultkey` backup, which this spec relies on).

## 1. The problem, and what this closes

Today on Windows the Vault key is an item in the Credential Manager, and that store opens for **any program running as the same account**: there is no per-program access list as on macOS. A program that never touches AgentMux's memory can read the key and, with the Vault file, open every secret. This is what common credential-stealing programs do to browsers and password managers.

Chrome closed the same hole for its cookie key with *app-bound encryption*: a small service running as the system holds the key's wrapping and gives it back only to a caller that is Chrome's own signed program. This spec does the same for AgentMux.

**What it guarantees (when turned on):**
- **G1.** A program that only reads the Credential Manager, DPAPI blobs, or AgentMux's data folder gets no usable key.
- **G2.** A program of the same account that connects to the service is refused unless it is AgentMux's own server, signed by AgentMux Corp's publisher identity, started by the service itself, and running with the process protections the server asks for at its start.
- **G3.** A copy of the data folder, a disk image or a backup taken to **another machine** gives no key (the wrapping is bound to this machine, and to its TPM where there is one).
- **G4.** Every release of the server unlocks at once (the check is the signature, not a file hash), a build that is not signed by us (a development build, a local build) does not, and a downgrade to an older server than the floor the service keeps does not.
- **G5.** Every unlock, refusal and update is written to the Windows event log with the caller's image and version, never a value.

**What it does not close** (the same honest limits as the baseline spec): an administrator or the system, a debugger with the debug privilege, kernel code, and code running inside AgentMux's own processes. A program that can drive AgentMux's own server through its own interfaces is a different question (the agent routes and the person-facing host calls have their own rules). Details of what an attacker can still try are kept in a private note, not here.

## 2. The design in one paragraph

A small program, `agentmux-keysvc.exe`, runs as a Windows service under the system account. It holds, for each Windows user, the Vault key wrapped by the machine (section 4). AgentMux's server asks it for the key over a named pipe at start. The service looks at who is asking (section 3) and answers only to AgentMux's own signed server. The person turns this on from a panel (section 6); the one UAC prompt installs the service, and everything else (moving the key in, checking it, removing the old copy, later updates) runs as the person with no prompt.

## 3. The service

**What it is.** One small Rust program (new crate `crates/keysvc`, binary `agentmux-keysvc.exe`), installed to `Program Files\AgentMux\KeyService\` (a folder only administrators can write), service name `AgentMuxKeyService`, display name "AgentMux Vault key protection", start type automatic, account LocalSystem with the privileges it does not need removed (`SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO`), a restricted service SID, and restart on failure. The service control code uses the `windows-service` crate that the server already depends on (version 0.8): **no new dependency.**

**The pipe.** `\\.\pipe\agentmux-vault-key`, created by the service with the first-instance flag, remote clients rejected, and an access list that lets authenticated local users connect and read and write (the real check is the caller check below, not the pipe's access list). One request and one answer per connection, length-prefixed, size-capped. Requests: `status`, `get`, `put`, `delete`, `update` (section 5). A request names the account (`vault-key` only in version 1: every other secret is sealed with it).

**The service starts the server.** In version 1 the service itself starts AgentMux's server for the person's session (after checking its signature), so the server it unlocks for is one the service started, not one that started on its own; the checks below then also confirm the caller is that process.

**Who is asking.** For each connection the service reads the caller's process id from the pipe (`GetNamedPipeClientProcessId`) and the user's identity from the pipe's impersonation, then accepts only if **all** hold:
1. **Image.** The process's image path comes from the kernel (`QueryFullProcessImageName`), and the file at that path is opened for read with write sharing denied. A running program's image cannot be rewritten or deleted, so what is checked is what runs. It is named `agentmux-srv-*.exe`.
2. **Signature.** The file's Authenticode signature verifies (`WinVerifyTrust`, cached revocation only, so a missing network does not stall a start; an expired certificate with a valid timestamp is accepted) and the signer's subject is the **AgentMux Corp** publisher identity compiled into the service. Both the subject and the product name in the file's version resource must match.
3. **Started by the service.** The caller is the server process the service started for this user's session, the one it still holds. A server started any other way is refused.
4. **Protections.** The process runs with the protections the server asks for at its start (`GetProcessMitigationPolicy` on the caller: data execution prevention, stack and heap hardening, dynamic code prohibited, extension points off, loading only from the system and the application folders), and with no debugger attached.
5. **Version floor.** Its file version is at or above the floor the service keeps (section 5).
6. **Same session and user.** It is the interactive user of the session that asked, in a session with no remote process in the chain.

**The server checks the other end too.** Before it sends anything (the key, in a `put`), the server confirms that the process on the pipe's server end is the service: the service process's image is in the service's own folder, signed by the company, and it is the registered service (`GetNamedPipeServerProcessId`). A program that made the pipe name first gets nothing.

A refusal answers with the failed rule's *name* only (so the person's `doctor` can say "the key service refused: the server is not signed by AgentMux Corp") and writes the event log line. Refusals do not count against any Vault pace: the key service is not the Vault's use path.

**Where the unlock happens.** Once, at the server's start, when the key is first needed. The server keeps it in memory as it does today (it already refuses other programs reading that memory). The service never holds the key unwrapped between requests. It answers at most a few unlocks a minute per user; a flood is refused and logged.

**Development and local builds.** They are not signed by the company, so the service refuses them, and they keep today's store (Credential Manager, or the file store). Nothing about a development machine changes unless the person who turns the protection on also runs a company-signed server.

## 4. Where the key is kept and how it is wrapped

**Per user.** The service keeps one file per Windows user (named by the user's security identifier) in `ProgramData\AgentMux\KeyService\`, a folder only the system and administrators can read or write. Two people on one machine each protect their own Vault; neither sees the other's.

**Wrapping, two layers, in this order:**
1. **System-scope DPAPI.** The key is protected by DPAPI *as the system account* (the same first layer Chrome uses). A program of an ordinary user cannot open it, and neither can another machine.
2. **The TPM, where there is one.** The first layer's output is encrypted with a non-exportable key held in the machine's TPM (`Microsoft Platform Crypto Provider`, a machine key, RSA with OAEP). The private half never leaves the TPM, so a stolen copy of the folder, even with the system's own DPAPI secrets, cannot be opened on another machine.

**Recommendation: both layers where the TPM exists, the first layer alone where it does not** (a virtual machine without a TPM, an older machine). The file's header says which layers it has and the panel shows it (section 6). It is not offered as a choice; the strongest the machine has is used.

**Cost to say honestly:** a layer bound to this machine means the key cannot move with the data. A TPM clear, a motherboard replacement or a reinstall of Windows makes the blob unopenable, as a reinstall already makes the Credential Manager item unreadable. The recovery is the `.vaultkey` backup (the backup spec, built in #50130). **So the panel shows the backup's state and offers "Make a recovery copy" before it turns the protection on**, and says plainly in one line what happens without one. It does not force it.

**Migration (turning it on).** The steps, in order, each leaving the key where it was if it fails:
1. The person clicks **Protect my Vault**. One UAC. The elevated step (the same helper pattern as the firewall setup: the same program started again with Windows' own administrator prompt) verifies that the program it runs from is signed by the company, copies the service program into its folder, registers and starts the service, and exits. It does **not** touch the key.
2. The server (not elevated) connects, and the service checks it as in section 3. The server reads the key from the Credential Manager as today and sends `put`.
3. The service wraps it and stores it, then the server sends `get` and compares: the key that comes back must equal the one it holds. Only then is "the key's home is the service" recorded in the data folder.
4. Only after step 3 the server deletes the Credential Manager item (and any file-store copy of the key). A crash between steps 3 and 4 leaves two copies, and the next start finishes step 4.
5. If anything fails before step 4, the Credential Manager item is still the home, the service is left installed and idle, and the panel says what failed and offers retry or remove.

**Fail closed.** If the home is the service and the service cannot be reached or refuses, the server does **not** fall back to the Credential Manager and does **not** make a new key. The Vault stays sealed, the start-up log and `agentmux doctor` say why and what to do ("start the service", "repair it", or restore the recovery copy), and the panel offers **Repair** (one UAC, restarts or reinstalls the service). The existing rule stands: no new Vault key while sealed data exists.

**Turning it off.** The panel's **Turn off protection** asks inside the panel (no modal), then: the server gets the key from the service, writes it back to the Credential Manager, reads it back and compares; then it asks the service to remove its blob; then, with one UAC, the service is stopped and removed. A key that cannot be read back (the service is gone and the blob unopenable) is the recovery-copy case, not a silent new key.

## 5. Updating the service without a prompt

The service is small and changes rarely, but a fixed service would be a problem. After the first install, it updates itself so an upgrade never shows a prompt:

1. A release carries the service program, signed like the rest. The newly started server compares its bundled service version with `status`'s and, if newer, sends `update` with the path of the new file. This request is accepted only from a caller that passes section 3.
2. The service **opens the file while impersonating the caller (so it can read only what the caller can), with write sharing denied, and copies the bytes itself** into its own administrator-only staging folder (the user can no longer change what is checked), then verifies the *staged* copy: the Authenticode signature, the same publisher identity, a version greater than its own, and the product name.
3. It renames its own running program aside (Windows allows renaming a running program), puts the new one in place, and restarts through the service manager. If the new one does not report healthy within 30 seconds, the old one is put back and the failure is logged and shown in the panel.
4. The `update` request may also raise the **version floor** for servers (section 3, item 5), never lower it. The floor is how a vulnerable older server is shut out.
5. **A change of publisher identity is never an update.** If the signer's name ever has to change, the new service asks for the person's UAC once (the panel's "Repair").

## 6. The panel

**Where.** Settings > Vault, a card "Protect the Vault key" shown only on Windows, and one quiet line offering it once in the Vault pane (with "Not now", remembered). A panel inside the element; **no modal anywhere**, including the confirmation of turning it off (the `ui-confirm-panels` skill). Text goes in `en.json` under `vault.keyService.*`; the words below are the first draft.

**States and their words:**
- **Off:** "Your Vault key is kept in Windows' Credential Manager, which any program you run can read. Protect it so only AgentMux can open it." Button **Protect my Vault**. Under it, small: "Windows will ask once for administrator permission. After that, upgrades never ask again." and the recovery-copy line: "Recovery copy: made on {date}" or "No recovery copy yet. If this computer's security chip is cleared or Windows is reinstalled, the Vault cannot be opened without one." with **Make a recovery copy**.
- **On:** "Protected: only AgentMux, signed by AgentMux Corp, can open your Vault key. Kept by {the security chip and Windows | Windows}." The date of the last unlock and a link "See unlocks and refusals" (the event log lines, never a value). Button **Turn off protection**, which opens an inline confirm in the card ("Your key goes back to the Credential Manager. Windows will ask once.").
- **Needs attention:** "The key service isn't running, so your Vault is locked." Button **Repair** (one UAC), and the recovery-copy line as a second way.
- **Refused:** "The key service refused this AgentMux: {the rule's name}." (an unsigned or older build, usually) with what to do.
- **Not available:** "Turning this on needs a company-signed AgentMux and permission to install a service. {Reason: this is a development build / your computer's policy blocks services / you are not allowed to approve an administrator prompt}." A standard user can still approve with an administrator's own credentials in Windows' prompt; the key stays this user's.

**Also shown in:** `agentmux doctor` (a `vault-key` line: home, layers, service state, last unlock), the start-up log's `secrets` line, and the user docs (agentmux-docs, same release).

## 7. The same gap on Linux (said, not built here)

The Linux desktop's Secret Service gives an unlocked collection to any program of the same user, and `systemd-creds` opens for any program of the user. The equivalent is a root-owned helper (a systemd socket-activated service, installed once with one `polkit` prompt) that checks the caller with `SO_PEERCRED` and `/proc/<pid>/exe`, wraps the key with the TPM through `systemd-creds` where there is one, and answers only to AgentMux's own server. Two things make it harder than Windows and need their own spec: there is **no Authenticode on Linux**, so "our own server" would have to be a file hash taken from a signed release manifest (the signed-checksums work), and a per-user install puts the server where the user can write, so a path check means nothing; it only makes sense for a system-wide package install (`.deb`, `.rpm`). **Recommendation: leave it for a later spec** after this one has shipped, and keep the protocol of section 3 the same so the server's client code is shared.

## 8. Does a Microsoft Store (MSIX) install carry the service?

**Probably yes, with two things I could not confirm, so the answer is "not yet known" rather than yes.**
- Microsoft's package manifest has a `desktop6:Service` element and a `windows.service` extension, which register a service with the package, including under the local system account ([the element's reference](https://learn.microsoft.com/en-us/uwp/schemas/appxpackage/uapmanifestschema/element-desktop6-service)). A system-account service needs the restricted capabilities `packagedServices` and `localSystemServices` as well as `runFullTrust` (as a developer write-up and a sample manifest show: [Advanced Installer's guide](https://www.advancedinstaller.com/msix-windows-services.html)).
- Not confirmed: whether the Store accepts those restricted capabilities for AgentMux (it needs Microsoft's approval of the listing), and whether a package with a service installs with no elevation for a standard user from the Store (the same guide says that packages with services need elevation to install; the Store's own installer runs with system rights, which I did not verify).
- The signature check in section 3 would change: a Store build is signed by the Store, not by our publisher. The caller identity there is the **package family name** from the process's token, which the system assigns and a program cannot fake, a stronger identity than a signature. The rest of the design stays.
- **Recommendation:** treat the Store build as a follow-up. Ask the Store listing's owner whether the capabilities would be approved before spending on it. The current Store job is non-blocking and the unpackaged installers are the main path.

## 9. Crates and the build

- **No new dependency.** `windows` (0.61, already in the lockfile through the launcher and the firewall helper) with the features for services, DPAPI and CNG (`Win32_Security_Cryptography`), Authenticode (`Win32_Security_WinTrust`), pipes, process and mitigation queries, and the event log; `windows-service` 0.8 (already a dependency of the server) for the service control code.
- **New crate** `crates/keysvc` for the service binary, and the pipe protocol types and the caller-policy decision in `agentmux-common` or in the crate, so the server's client and the service share one definition. The caller policy is a **pure function** of facts (image name, signer, parent, protections, version, floor), so it is tested without Windows.
- The server's client lives with `secret_store` (a third home for the Vault key beside the OS store and the file store), chosen by the recorded home, and used on Windows only.
- The company publisher identity is a compile-time constant of the service. The CI build that tests the service signs with a self-signed test certificate and builds the service with that certificate's name through a build-time environment variable (never a run-time switch), so the shipped service has no test mode.

## 10. Tests, and what lands before beta

**Pure tests (no Windows):** the caller policy table (each of the six rules failing alone, and all passing); the pipe framing and size caps; the blob format with a stand-in wrap (header says the layers, a damaged blob is an error, never read as empty); the version floor only rises; migration steps with a fault injected after each step (key still at the old home, or both copies, never none); fail closed when the service is unreachable (no new key); turning off with an unreadable blob.

**Windows runner (administrator, so no prompt):** install, `status`, `put`/`get` round trip, wrong caller refused (an unsigned program, a program with the right name but not signed, a server started by a different parent, an older version), per-user separation with two accounts, update with a good and a bad (unsigned, older, wrong publisher) file, update that fails its health check rolls back, uninstall, repair after the service is stopped. A TPM-less machine and one with a TPM (the second on a lab machine).

**Manual, by a tester on a real machine:** the panel's states and words, the UAC appears exactly once for on, once for off, and never in an upgrade, and the recovery copy restores after the chip's key is gone (a lab of the operator's choosing, not run here).

**Slices, and what lands before the January beta** (the operator's freeze exception covers this item):
1. **S1:** the service, protocol, caller policy, wrapping, install and uninstall flags, the server's client, behind a switch that is off; tests above.
2. **S2:** the panel, migration and turn-off, `doctor`, the start-up line, user docs.
3. **S3:** the self-update and the version floor.
4. **After beta, separate specs:** a Store (MSIX) service (section 8), the Linux helper (section 7), and a Windows Hello lock for person-only entries (section 11).

## 11. Decision for the operator: a Windows Hello lock for person-only entries

Optional, and this spec **recommends not including it in version 1.** A Hello lock would make the key (or a second key for person-only entries) open only with the person's face, fingerprint or PIN. The cost is a prompt: the Vault key is needed at every server start, and the baseline's hard rule is that no new prompt appears on any platform. A narrower form, a Hello check only when an agent uses a *person-only* entry (those already ask the person every time), would sit on top of the service and adds no new prompt that is not already there, but it needs a design of its own: Hello's consent check on its own returns only a yes, so to bind it to the key the service would hold a Hello-protected key and ask for a signature. **Decision wanted:** leave it for a later spec (recommended), or specify it next.

## 12. Open questions for the security lead

- Subject-name pin versus pinning the issuing certificate authority as well, for the day the signing certificate changes (section 5, item 5 says a change of identity asks for a UAC; a renewal under the same name does not).
- Whether an event-log line per unlock is too noisy for a machine that restarts the server often (it unlocks once per start).
- Whether the version floor should be raised by the service's own `update` only, or also by a signed statement in the release (the first is simpler).
